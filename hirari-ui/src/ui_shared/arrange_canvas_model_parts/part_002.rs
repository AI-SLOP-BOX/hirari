

pub fn piano_roll_geometry(
    width: f32,
    height: f32,
    timeline_end_beats: f32,
    notes: &[PianoNote],
) -> PianoRollGeometry {
    // A freshly constructed geometry starts fit-to-its-span: reset any
    // window start a previous paint on this thread resolved, so the
    // constructor's callers (tests, the app's initial geometry) keep
    // the historical beat-0 mapping. The piano paint sets the resolved
    // window start right after constructing its geometry.
    set_piano_roll_window_start(0.0);
    let width = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    let height = if height.is_finite() {
        height.max(0.0)
    } else {
        0.0
    };
    let timeline_end = if timeline_end_beats.is_finite() {
        timeline_end_beats.max(1.0)
    } else {
        1.0
    };
    let (top_pitch, bottom_pitch) = match (
        notes.iter().map(|note| note.pitch).min(),
        notes.iter().map(|note| note.pitch).max(),
    ) {
        (Some(low), Some(high)) => {
            let top = high.saturating_add(2).min(127);
            let bottom = low.saturating_sub(2);
            // Always show at least an octave so a lone note has context.
            let bottom = bottom.min(top.saturating_sub(12));
            (top, bottom)
        }
        _ => (72, 60),
    };
    let rows = (top_pitch - bottom_pitch + 1).max(1) as f32;
    PianoRollGeometry {
        px_per_beat: width / timeline_end,
        px_per_pitch: height / rows,
        top_pitch,
        bottom_pitch,
    }
}

#[cfg(test)]
#[path = "../arrange_model_tests.rs"]
mod tests;

/// Which clip fade handle a point lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipFadeEdge {
    In,
    Out,
}

/// Body rect of a clip in one lane, in canvas-local pixels. Shares the exact
/// formulas the arrange paint uses, so handles and hits cannot drift apart.
pub fn clip_body_rect(
    geometry: &ArrangeCanvasGeometry,
    lane_top: f32,
    lane_height: f32,
    clip: &ArrangeClip,
) -> (f32, f32, f32, f32) {
    let clip_height = (lane_height - 4.0).clamp(2.0, 42.0);
    let clip_y = lane_top + (lane_height - clip_height) / 2.0;
    (
        geometry.x_for_beat(clip.start_beat),
        clip_y,
        (f64::from(clip.length_beats) * f64::from(geometry.px_per_beat)).max(4.0) as f32 - 2.0,
        clip_height,
    )
}

/// Y of the clip-gain line inside a clip body: gain 0 sits on the body's
/// bottom edge, 2 on the top edge, unity at the middle.
pub fn clip_gain_line_y(lane_top: f32, lane_height: f32, gain: f32) -> f32 {
    let (_, clip_y, _, clip_height) = {
        let clip_height = (lane_height - 4.0).clamp(2.0, 42.0);
        let clip_y = lane_top + (lane_height - clip_height) / 2.0;
        (0.0, clip_y, 0.0, clip_height)
    };
    clip_y + clip_height * (1.0 - gain.clamp(0.0, 2.0) / 2.0)
}

/// Clip gain at a canvas y (inverse of [`clip_gain_line_y`]).
pub fn clip_gain_at_y(lane_top: f32, lane_height: f32, y: f32) -> f32 {
    let clip_height = (lane_height - 4.0).clamp(2.0, 42.0);
    let clip_y = lane_top + (lane_height - clip_height) / 2.0;
    if clip_height <= 0.0 || !y.is_finite() {
        return 1.0;
    }
    (1.0 - (y - clip_y) / clip_height) * 2.0
}

/// Fade handle hit: the small square at the top edge of an audio clip,
/// horizontally at the current fade boundary.
pub fn clip_fade_handle_at(
    geometry: &ArrangeCanvasGeometry,
    lane_top: f32,
    lane_height: f32,
    clip: &ArrangeClip,
    x: f32,
    y: f32,
) -> Option<ClipFadeEdge> {
    const HANDLE_PX: f32 = 7.0;
    let (clip_x, clip_y, clip_width, _) = clip_body_rect(geometry, lane_top, lane_height, clip);
    if clip_width <= HANDLE_PX * 4.0 {
        return None;
    }
    let handle_y = clip_y + 2.0;
    let fade_in_x = clip_x + clip.fade_in * clip_width;
    let fade_out_x = clip_x + clip_width - clip.fade_out * clip_width;
    if (x - fade_in_x).abs() <= HANDLE_PX && (y - handle_y).abs() <= HANDLE_PX {
        Some(ClipFadeEdge::In)
    } else if (x - fade_out_x).abs() <= HANDLE_PX && (y - handle_y).abs() <= HANDLE_PX {
        Some(ClipFadeEdge::Out)
    } else {
        None
    }
}

/// Clip-gain line hit: the horizontal gain line inside a selected clip.
pub fn clip_gain_handle_at(
    geometry: &ArrangeCanvasGeometry,
    lane_top: f32,
    lane_height: f32,
    clip: &ArrangeClip,
    x: f32,
    y: f32,
) -> bool {
    const LINE_PX: f32 = 6.0;
    let (clip_x, _, clip_width, _) = clip_body_rect(geometry, lane_top, lane_height, clip);
    if clip_width <= LINE_PX * 4.0 {
        return false;
    }
    let line_y = clip_gain_line_y(lane_top, lane_height, clip.gain);
    x >= clip_x && x <= clip_x + clip_width && (y - line_y).abs() <= LINE_PX
}

/// Snaps a beat position to the current snap division (4 beats per bar;
/// `step` is the division in beats, e.g. 0.25 for 1/16).
pub fn snap_beats(beat: f32, step: f32) -> f32 {
    if !beat.is_finite() || step <= 0.0 {
        return 0.0;
    }
    (beat / step).round() * step
}

/// A ruler cycle drag spans from the snapped anchor to the snapped
/// current beat, in either direction. Zero span is rejected so a plain
/// ruler click never rewrites the loop range.
pub fn cycle_range_from_drag(anchor: f32, beat: f32) -> Option<(f32, f32)> {
    let (start, end) = if beat < anchor {
        (beat, anchor)
    } else {
        (anchor, beat)
    };
    (end > start && start.is_finite() && end.is_finite()).then_some((start, end))
}
