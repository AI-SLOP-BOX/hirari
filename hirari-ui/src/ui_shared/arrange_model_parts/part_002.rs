

/// The normalized ease fraction at `amount` for any curve shape,
/// mirroring `curve_eval::evaluate_ease` in hirari-core-bridge (which
/// is `pub(crate)` there, so the UI carries the same math): Shortcut
/// is the legacy sigmoid, Linear is the identity, Step holds 0 until
/// `amount == 1`, and Bézier raises through its control points.
pub fn eased_amount(curve: Curve, amount: f32) -> f32 {
    match curve {
        Curve::Shortcut(weight) => shaped_amount(amount, weight),
        Curve::Shaped(Shape::Linear) => amount,
        Curve::Shaped(Shape::Step) => {
            if amount >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        Curve::Shaped(Shape::Bezier { p }) => bezier_raise(&p, amount),
    }
}

/// Interpolated lane value between two neighbouring points at
/// normalized `amount`, driven by the left point's curve.
pub fn automation_segment_value(
    left_value: f32,
    right_value: f32,
    amount: f32,
    curve: Curve,
) -> f32 {
    left_value + (right_value - left_value) * eased_amount(curve, amount)
}

/// Human-readable curve shape name for edit feedback.
pub fn curve_shape_name(curve: Curve) -> String {
    match curve {
        Curve::Shortcut(weight) => format!("Shortcut ({weight:.2})"),
        Curve::Shaped(Shape::Linear) => "Linear".to_owned(),
        Curve::Shaped(Shape::Step) => "Step".to_owned(),
        Curve::Shaped(Shape::Bezier { .. }) => "Bezier".to_owned(),
    }
}

/// The next shape in the curve cycler order
/// Shortcut → Linear → Step → Bézier → Shortcut (core default). The
/// Bézier step uses the canonical ease control points the core
/// contract tests and docs use.
pub fn cycle_curve(curve: Curve) -> Curve {
    match curve {
        Curve::Shortcut(_) => Curve::Shaped(Shape::Linear),
        Curve::Shaped(Shape::Linear) => Curve::Shaped(Shape::Step),
        Curve::Shaped(Shape::Step) => Curve::Shaped(Shape::Bezier {
            p: [Point { x: 0.25, y: 0.1 }, Point { x: 0.75, y: 0.9 }],
        }),
        Curve::Shaped(Shape::Bezier { .. }) => Curve::default(),
    }
}

/// Subdivisions used to bake shaped segments into the native lane,
/// matching `LANE_BAKE_SUBDIVISIONS` in the core evaluator.
const LANE_BAKE_SUBDIVISIONS: usize = 16;

fn push_lane_point(out: &mut Vec<f64>, last_time: &mut f64, time: f64, value: f64, curve: f64) {
    if !time.is_finite() || !value.is_finite() || time <= *last_time {
        return;
    }
    *last_time = time;
    out.extend_from_slice(&[time, value, curve]);
}

/// Packs beat-space points into the native `[time, value, curve]`
/// triples `set_automation_data` / `set_plugin_automation` consume,
/// mirroring the core `pack_lane_triples` bake: Shortcut weights pass
/// through exactly, Linear is shortcut weight 0, and Step/Bézier
/// segments (driven by the left point) bake to linear sub-points so
/// the shaped drawing survives the f32 native lane. The final point
/// has no segment; its Shortcut weight is still written back (the
/// native lane stores it) so untouched points round-trip byte-wise,
/// while a shaped final point carries no segment to bake.
pub fn pack_automation_points(
    points: &[AutomationPoint],
    beats_to_samples: impl Fn(f64) -> f64,
) -> Vec<f64> {
    let mut out = Vec::with_capacity(points.len() * 3);
    let mut last_time = f64::NEG_INFINITY;
    for (index, point) in points.iter().enumerate() {
        let time = beats_to_samples(f64::from(point.beat.max(0.0))).round();
        let value = f64::from(point.value);
        match points.get(index + 1) {
            None => {
                let curve = match point.curve {
                    Curve::Shortcut(weight) => f64::from(weight.clamp(-1.0, 1.0)),
                    Curve::Shaped(_) => 0.0,
                };
                push_lane_point(&mut out, &mut last_time, time, value, curve);
            }
            Some(next) => {
                let next_time = beats_to_samples(f64::from(next.beat.max(0.0))).round();
                let next_value = f64::from(next.value);
                match point.curve {
                    Curve::Shortcut(weight) => push_lane_point(
                        &mut out,
                        &mut last_time,
                        time,
                        value,
                        f64::from(weight.clamp(-1.0, 1.0)),
                    ),
                    Curve::Shaped(Shape::Linear) => {
                        push_lane_point(&mut out, &mut last_time, time, value, 0.0)
                    }
                    Curve::Shaped(Shape::Step) | Curve::Shaped(Shape::Bezier { .. }) => {
                        push_lane_point(&mut out, &mut last_time, time, value, 0.0);
                        // One sample short of the segment end: the next
                        // point owns that time, as in the core bake.
                        let ceiling = next_time - 1.0;
                        for subdivision in 1..LANE_BAKE_SUBDIVISIONS {
                            let amount = subdivision as f32 / LANE_BAKE_SUBDIVISIONS as f32;
                            let ease = f64::from(eased_amount(point.curve, amount));
                            let baked_time = (time + (next_time - time) * f64::from(amount))
                                .round()
                                .min(ceiling);
                            let baked_value = value + (next_value - value) * ease;
                            push_lane_point(&mut out, &mut last_time, baked_time, baked_value, 0.0);
                        }
                    }
                }
            }
        }
    }
    out
}

/// Display name for an engine plugin-type id, mirroring the names the
/// the track-sync path publishes for the built-in chain.
pub fn plugin_name(plugin_type: u32, index: usize) -> String {
    match plugin_type {
        0 => "Hirari Limiter".to_owned(),
        1 => "Hirari Compressor".to_owned(),
        2 => "Hirari Gate".to_owned(),
        3 => "Tube Saturation".to_owned(),
        4 => "Hirari Transient".to_owned(),
        5 => "Hirari De-Esser".to_owned(),
        6 => "Hirari Delay".to_owned(),
        7 => "Hirari Reverb".to_owned(),
        8 => "Hirari Dynamic EQ".to_owned(),
        9 => "Hirari Mid/Side".to_owned(),
        10 => "Hirari Width".to_owned(),
        hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE => {
            "Hirari EQ".to_owned()
        }
        _ => format!("Plugin {}", index + 1),
    }
}

/// A timeline marker. `color` is the engine's `#rrggbb` marker color as
/// RGB, matching the marker color so a project keeps its marker
/// colors across the backend migration.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrangeMarker {
    pub id: u32,
    pub label: String,
    pub beat: f64,
    pub color: [u8; 3],
    pub end_beat: Option<f64>,
}

/// The rotating lane palette shared with the track-sync path so a project
/// keeps its colors across the backend migration.
pub fn track_color(index: usize) -> [u8; 3] {
    const COLORS: [[u8; 3]; 11] = [
        [246, 130, 73],  // Drums
        [245, 94, 144],  // Bass
        [236, 74, 147],  // Sub
        [166, 111, 245], // Chords
        [71, 169, 242],  // Lead
        [65, 211, 218],  // Pads
        [106, 226, 115], // Guitar L
        [85, 206, 119],  // Guitar R
        [252, 194, 80],  // Vocals
        [247, 208, 58],  // BGV
        [168, 131, 232], // FX
    ];
    COLORS[index % COLORS.len()]
}

/// Validates and deduplicates the flat `[beat, numerator, denominator, ...]`
/// time-signature event stream published by the engine.
pub fn valid_time_signatures(events: &[f64]) -> Vec<(f64, u8, u8)> {
    let mut meters = events
        .chunks_exact(3)
        .filter_map(|event| {
            let beat = event[0];
            let numerator = event[1];
            let denominator = event[2];
            if !beat.is_finite()
                || beat < 0.0
                || !numerator.is_finite()
                || numerator.fract() != 0.0
                || !(1.0..=32.0).contains(&numerator)
                || !denominator.is_finite()
                || denominator.fract() != 0.0
                || ![1.0, 2.0, 4.0, 8.0, 16.0, 32.0].contains(&denominator)
            {
                return None;
            }
            Some((beat, numerator as u8, denominator as u8))
        })
        .collect::<Vec<_>>();
    meters.sort_by(|left, right| left.0.total_cmp(&right.0));

    let mut unique_meters = Vec::with_capacity(meters.len());
    for meter in meters {
        if let Some(previous) = unique_meters.last_mut() {
            let previous: &mut (f64, u8, u8) = previous;
            if (previous.0 - meter.0).abs() <= f64::EPSILON {
                *previous = meter;
                continue;
            }
        }
        unique_meters.push(meter);
    }
    unique_meters
}

/// The active meter at a beat, defaulting to 4/4 before the first event.
pub fn time_signature_at(events: &[(f64, u8, u8)], beat: f32) -> (u8, u8) {
    events
        .iter()
        .take_while(|event| event.0 <= f64::from(beat.max(0.0)) + 1e-6)
        .last()
        .map(|event| (event.1, event.2))
        .unwrap_or((4, 4))
}

/// Rounds the last clip end up to a musical bar boundary (respecting meter
/// changes) and leaves at least 128 beats of arrange room.
pub fn arrangement_timeline_end(last_clip_end: f32, events: &[(f64, u8, u8)]) -> f32 {
    const EPSILON_BEATS: f64 = 1e-6;
    let last_clip_end = f64::from(last_clip_end.max(0.0));
    let active_meter = events
        .iter()
        .take_while(|event| event.0 <= last_clip_end + EPSILON_BEATS)
        .last()
        .copied()
        .unwrap_or((0.0, 4, 4));
    let bar_length = f64::from(active_meter.1) * 4.0 / f64::from(active_meter.2);
    let bars_from_anchor = ((last_clip_end - active_meter.0).max(0.0) / bar_length).ceil();
    let mut boundary = active_meter.0 + bars_from_anchor * bar_length;
    if boundary + EPSILON_BEATS < last_clip_end {
        boundary += bar_length;
    }
    if let Some(next_meter) = events.iter().find(|event| {
        event.0 > active_meter.0 + EPSILON_BEATS && event.0 <= boundary + EPSILON_BEATS
    }) {
        boundary = next_meter.0;
    }

    // A meter change inside the bar that starts at the boundary interrupts
    // that bar, so snap the boundary to the change and re-check from there.
    // With no interrupting change the boundary is already a bar line, so
    // stop: advancing unconditionally here overshot the rounded-up boundary
    // by up to four bars.
    for _ in 0..4 {
        let meter = events
            .iter()
            .take_while(|event| event.0 <= boundary + EPSILON_BEATS)
            .last()
            .copied()
            .unwrap_or((0.0, 4, 4));
        let next_bar = boundary + f64::from(meter.1) * 4.0 / f64::from(meter.2);
        match events
            .iter()
            .find(|event| event.0 > boundary + EPSILON_BEATS && event.0 < next_bar - EPSILON_BEATS)
        {
            Some(event) => boundary = event.0,
            None => break,
        }
    }

    let timeline_end = boundary as f32;
    if timeline_end.is_finite() {
        timeline_end.max(128.0)
    } else {
        128.0
    }
}

/// The ruler measure lines through `end_beat`, honoring meter changes.
pub fn arrangement_measure_starts(events: &[f64], end_beat: f32) -> Vec<MeasureStart> {
    const MAX_MEASURE_MARKERS: usize = 16_384;
    let mut unique_meters = valid_time_signatures(events);
    if unique_meters
        .first()
        .is_none_or(|meter| meter.0 > f64::EPSILON)
    {
        unique_meters.insert(0, (0.0, 4, 4));
    }

    let end_beat = f64::from(end_beat.max(0.0));
    let mut starts = Vec::with_capacity(128);
    starts.push(MeasureStart {
        beat: 0.0,
        number: 1,
    });
    for (index, (segment_start, numerator, denominator)) in
        unique_meters.iter().copied().enumerate()
    {
        if segment_start > end_beat {
            break;
        }
        if segment_start > starts.last().map_or(0.0, |marker| f64::from(marker.beat)) + 1e-6 {
            starts.push(MeasureStart {
                beat: segment_start as f32,
                number: starts.len() as i32 + 1,
            });
        }
        let segment_end = unique_meters
            .get(index + 1)
            .map_or(end_beat, |next| next.0.min(end_beat));
        let beats_per_measure = f64::from(numerator) * 4.0 / f64::from(denominator);
        let mut next_start = segment_start + beats_per_measure;
        while next_start < segment_end - 1e-6
            && next_start <= end_beat
            && starts.len() < MAX_MEASURE_MARKERS
        {
            starts.push(MeasureStart {
                beat: next_start as f32,
                number: starts.len() as i32 + 1,
            });
            next_start += beats_per_measure;
        }
        if starts.len() >= MAX_MEASURE_MARKERS {
            break;
        }
    }
    starts
}

/// Collapses note spans into contiguous clips. Notes closer than a quarter
/// beat belong to one region; a larger gap starts a new take. Spans are sorted
/// internally, so callers may pass them in any order.
pub fn group_midi_spans(spans: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    const MAX_GAP_BEATS: f64 = 0.25;
    let mut spans = spans;
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut groups: Vec<(f64, f64)> = Vec::new();
    for span in spans {
        match groups.last_mut() {
            Some(group) if span.0 - group.1 <= MAX_GAP_BEATS => {
                group.1 = group.1.max(span.1);
            }
            _ => groups.push((span.0, span.1)),
        }
    }
    groups
}

#[derive(Deserialize)]
struct RegionLayout {
    id: u32,
    name: String,
    start: u64,
    len: u64,
    #[serde(default)]
    sync_group: u32,
    #[serde(default)]
    source_offset: u64,
    #[serde(default)]
    base_source_offset: u64,
    #[serde(default)]
    base_length: u64,
    #[serde(default)]
    source_length: u64,
    #[serde(default)]
    source_sample_rate: f64,
    #[serde(default)]
    reverse: bool,
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    locked: bool,
    #[serde(default)]
    fade_in_samples: u64,
    #[serde(default)]
    fade_out_samples: u64,
    #[serde(default)]
    fade_in_shape: u8,
    #[serde(default)]
    fade_out_shape: u8,
    #[serde(default = "default_clip_gain")]
    clip_gain: f32,
    #[serde(default)]
    pitch_semitones: f32,
    #[serde(default = "default_warp_ratio")]
    warp_ratio: f64,
    #[serde(default)]
    pitch_preserve_warp: bool,
    #[serde(default = "default_loop_count")]
    loop_count: u32,
    #[serde(default)]
    warp_markers: Vec<WarpMarkerLayout>,
}

#[derive(Deserialize)]
struct WarpMarkerLayout {
    #[serde(default)]
    source_sample: u64,
    #[serde(default)]
    timeline_sample: u64,
}

fn default_warp_ratio() -> f64 {
    1.0
}

fn default_loop_count() -> u32 {
    1
}

fn default_clip_gain() -> f32 {
    1.0
}

#[derive(Deserialize)]
struct TrackLayout {
    id: u32,
    name: String,
    #[serde(rename = "type")]
    track_type: String,
    // Required exactly as in the track-sync path; the engine always
    // publishes them, and a snapshot missing them is not a track list.
    volume: f32,
    pan: f32,
    mute: bool,
    #[serde(default)]
    solo: bool,
    #[serde(default)]
    record_armed: bool,
    #[serde(default)]
    phase_invert: bool,
    #[serde(default)]
    track_delay_samples: u32,
    #[serde(default)]
    expression_map: Vec<hirari_core_bridge::project_contracts::ExpressionMapEntry>,
    #[serde(default)]
    plugin_types: Vec<u32>,
    #[serde(default)]
    plugin_bypass: Vec<bool>,
    #[serde(default)]
    volume_automation: Vec<AutomationLayoutPoint>,
    #[serde(default)]
    pan_automation: Vec<AutomationLayoutPoint>,
    #[serde(default)]
    plugin_automation: Vec<PluginAutoLaneLayout>,
    #[serde(default)]
    regions: Vec<RegionLayout>,
}

/// One persisted plugin-parameter automation lane.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginAutoLane {
    pub plugin_index: u32,
    pub parameter_id: u32,
    pub points: Vec<AutomationPoint>,
}

#[derive(Deserialize)]
struct PluginAutoLaneLayout {
    #[serde(default)]
    plugin_index: u32,
    #[serde(default)]
    parameter_id: u32,
    #[serde(default)]
    points: Vec<AutomationLayoutPoint>,
}

#[derive(Deserialize)]
struct AutomationLayoutPoint {
    time: f64,
    value: f32,
    #[serde(default)]
    curve: Curve,
}

/// Mirrors the automation conversion: integer sample times become
/// beats, values clamp to the lane range, invalid rows drop.
fn parse_automation(
    points: Vec<AutomationLayoutPoint>,
    samples_to_beats: impl Fn(u64) -> f64,
    min_value: f32,
    max_value: f32,
) -> Vec<AutomationPoint> {
    points
        .into_iter()
        .filter_map(|point| {
            if !point.time.is_finite()
                || point.time < 0.0
                || point.time.fract() != 0.0
                || !point.value.is_finite()
                || !point.curve.is_valid()
            {
                return None;
            }
            let beat = samples_to_beats(point.time as u64);
            if !beat.is_finite() {
                return None;
            }
            Some(AutomationPoint {
                beat: beat as f32,
                value: point.value.clamp(min_value, max_value),
                curve: point.curve,
            })
        })
        .collect()
}

/// Reduces the native project layout JSON to arrangement lanes. Malformed
/// input yields `None` (so a poll mirror can keep its last good state);
/// a well-formed `"[]"` yields `Some(vec![])`. [`parse_arrange_tracks`]
/// stays the `unwrap_or_default` wrapper for the existing callers.
pub fn try_parse_arrange_tracks(
    layout_json: &str,
    samples_to_beats: impl Fn(u64) -> f64,
) -> Option<Vec<ArrangeTrack>> {
    try_parse_arrange_tracks_with_hitpoints(
        layout_json,
        samples_to_beats,
        &std::collections::HashMap::new(),
    )
}

/// Like [`try_parse_arrange_tracks`], but also fills each clip's
/// `hitpoints` from a caller-supplied region-id → source-samples
/// map. The layout JSON itself carries no hitpoints (the mirror is
/// Core-side only), so callers with a core build the map from
/// `hitpoints_json()` once per refresh; callers without one use
/// [`try_parse_arrange_tracks`] (empty sets) and may attach later
/// via [`attach_region_hitpoints`].
pub fn try_parse_arrange_tracks_with_hitpoints(
    layout_json: &str,
    samples_to_beats: impl Fn(u64) -> f64,
    hitpoints_by_region: &std::collections::HashMap<u32, Vec<u64>>,
) -> Option<Vec<ArrangeTrack>> {
    let layouts = serde_json::from_str::<Vec<TrackLayout>>(layout_json).ok()?;
    Some(
        layouts
            .into_iter()
            .enumerate()
            .map(|(index, layout)| {
                let volume_automation =
                    parse_automation(layout.volume_automation, &samples_to_beats, 0.0, 2.0);
                let pan_automation =
                    parse_automation(layout.pan_automation, &samples_to_beats, -1.0, 1.0);
                let clips = layout
                    .regions
                    .into_iter()
                    .filter(|region| region.id != 0 && region.len != 0)
                    .map(|region| {
                        let name = display_region_name(&region.name);
                        let start_beat = samples_to_beats(region.start);
                        let loop_count = region.loop_count.max(1);
                        let total_length = region.len.saturating_mul(u64::from(loop_count));
                        let end_beat = samples_to_beats(region.start.saturating_add(total_length));
                        ArrangeClip {
                            id: region.id as i32,
                            name,
                            start_beat: start_beat.max(0.0) as f32,
                            length_beats: (end_beat - start_beat).max(0.0) as f32,
                            midi: false,
                            midi_onsets: None,
                            sync_group: region.sync_group,
                            // Same trim-fraction formulas as the track
                            // sync, so both surfaces trim the same window.
                            trim_start: if region.base_length == 0 {
                                0.0
                            } else {
                                region
                                    .source_offset
                                    .saturating_sub(region.base_source_offset)
                                    as f32
                                    / region.base_length as f32
                            },
                            trim_end: if region.base_length == 0 {
                                1.0
                            } else {
                                (region
                                    .source_offset
                                    .saturating_sub(region.base_source_offset)
                                    .saturating_add(if region.source_length == 0 {
                                        region.len
                                    } else {
                                        region.source_length
                                    })) as f32
                                    / region.base_length as f32
                            },
                            reverse: region.reverse,
                            fade_in: if region.len == 0 {
                                0.0
                            } else {
                                region.fade_in_samples as f32 / region.len as f32
                            },
                            fade_out: if region.len == 0 {
                                0.0
                            } else {
                                region.fade_out_samples as f32 / region.len as f32
                            },
                            fade_in_shape: region.fade_in_shape,
                            fade_out_shape: region.fade_out_shape,
                            pitch_semitones: region.pitch_semitones,
                            warp_ratio: region.warp_ratio,
                            pitch_preserve_warp: region.pitch_preserve_warp,
                            loop_count,
                            gain: region.clip_gain.clamp(0.0, 2.0),
                            muted: region.muted,
                            locked: region.locked,
                            warp_markers: region
                                .warp_markers
                                .iter()
                                .map(|marker| (marker.source_sample, marker.timeline_sample))
                                .collect(),
                            source_length: region.source_length,
                            // The layout publishes no hitpoints; the
                            // caller-supplied mirror map (empty for
                            // the plain parser) fills them here.
                            hitpoints: hitpoints_by_region
                                .get(&region.id)
                                .map(|sources| {
                                    let mut sources = sources.clone();
                                    sources.sort_unstable();
                                    sources.dedup();
                                    sources
                                })
                                .unwrap_or_default(),
                            source_offset: region.source_offset,
                            source_sample_rate: region.source_sample_rate,
                            // Bridge-side snapshot only; attached at refresh.
                            comp_takes: Vec::new(),
                        }
                    })
                    .collect();
                ArrangeTrack {
                    id: layout.id,
                    name: layout.name,
                    kind: layout.track_type,
                    color: track_color(index),
                    clips,
                    volume: layout.volume,
                    pan: layout.pan,
                    muted: layout.mute,
                    solo: layout.solo,
                    record_armed: layout.record_armed,
                    phase_inverted: layout.phase_invert,
                    delay_samples: layout.track_delay_samples,
                    expression_map: layout.expression_map,
                    plugin_types: layout.plugin_types,
                    plugin_bypass: layout.plugin_bypass,
                    volume_automation,
                    pan_automation,
                    plugin_automation: layout
                        .plugin_automation
                        .into_iter()
                        .map(|lane| PluginAutoLane {
                            plugin_index: lane.plugin_index,
                            parameter_id: lane.parameter_id,
                            points: parse_automation(
                                lane.points,
                                |sample| samples_to_beats(sample),
                                0.0,
                                1.0,
                            ),
                        })
                        .collect(),
                    // Bridge-side mirror only; attached at refresh.
                    visual_color: None,
                    hidden: false,
                    stack_collapsed: false,
                }
            })
            .collect(),
    )
}

/// Reduces the native project layout JSON to arrangement lanes. Malformed or
/// empty input yields no tracks; the caller keeps its last snapshot in that
/// case rather than blanking the arranger during startup/offline states.
pub fn parse_arrange_tracks(
    layout_json: &str,
    samples_to_beats: impl Fn(u64) -> f64,
) -> Vec<ArrangeTrack> {
    try_parse_arrange_tracks(layout_json, samples_to_beats).unwrap_or_default()
}

/// Region snapshots often use the source path as their default label. Keep
/// user-authored names intact, but turn path-derived labels into compact clip
/// names so the arrange lane shows the media identity instead of directories.
fn display_region_name(name: &str) -> String {
    if !name.contains('/') && !name.contains('\\') {
        return name.to_owned();
    }
    let file_name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    std::path::Path::new(file_name)
        .file_stem()
        .and_then(|value| value.to_str())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(file_name)
        .to_owned()
}

/// Parses the engine marker snapshot, dropping invalid rows. A missing or
/// malformed `color` falls back to the same default as the marker sync
/// uses, rather than discarding the whole snapshot.
pub fn try_parse_markers(markers_json: &str) -> Option<Vec<ArrangeMarker>> {
    #[derive(Deserialize)]
    struct MarkerLayout {
        id: u32,
        label: String,
        beat: f64,
        #[serde(default)]
        color: String,
        #[serde(default)]
        end_beat: Option<f64>,
    }
    let markers = serde_json::from_str::<Vec<MarkerLayout>>(markers_json).ok()?;
    let mut markers = markers
        .into_iter()
        .filter(|marker| marker.id != 0 && marker.beat.is_finite() && marker.beat >= 0.0)
        .map(|marker| {
            let rgb =
                u32::from_str_radix(marker.color.trim_start_matches('#'), 16).unwrap_or(0x6472a8);
            // An invalid range end degrades to a point marker; it never
            // drops the marker itself.
            let end_beat = marker
                .end_beat
                .filter(|end| end.is_finite() && *end > marker.beat);
            ArrangeMarker {
                id: marker.id,
                label: marker.label,
                beat: marker.beat,
                color: [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8],
                end_beat,
            }
        })
        .collect::<Vec<_>>();
    markers.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    Some(markers)
}

/// One authored repeat section mirrored from the engine
/// (batch 572): an id plus its beat range.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrangeRepeatSection {
    pub id: u32,
    pub start_beat: f64,
    pub end_beat: f64,
}
