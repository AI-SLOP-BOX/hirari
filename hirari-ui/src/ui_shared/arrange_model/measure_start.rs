
use hirari_core_bridge::project_contracts::{Curve, Point, Shape};
use serde::Deserialize;

/// One ruler measure line. `number` is the 1-based measure index.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasureStart {
    pub beat: f32,
    pub number: i32,
}

/// One segment of the active comp (`current_comp` rows of the engine's
/// comping snapshot): absolute timeline samples, one owning take, and the
/// crossfade the boundary keeps. Mirrors the card's segment shape so the
/// canvas lanes and the card buttons agree on boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct CompSegment {
    pub take_id: u32,
    pub start: u64,
    pub len: u64,
    #[serde(default)]
    pub crossfade_samples: u32,
}

impl CompSegment {
    pub fn end(&self) -> u64 {
        self.start.saturating_add(self.len)
    }
}

/// One native region carrying a take's audio (`track_id` + `region_id` as
/// published inside each take row of the snapshot).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct CompTakeRegion {
    pub track_id: u32,
    pub region_id: u32,
}

/// A single recorded take from the engine's comping snapshot. `regions`
/// links the take to the arrangement clips that carry it (the attach seam
/// for the canvas lanes); `segments` is *not* published per take — the
/// snapshot carries segments once in `current_comp`, and
/// [`try_parse_comping_takes`] distributes each segment onto its owning
/// take so a lane row can highlight exactly its own ranges.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct CompTake {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub start_sample: u64,
    #[serde(default)]
    pub end_sample: u64,
    #[serde(default)]
    pub regions: Vec<CompTakeRegion>,
    /// MIDI lane form (batch 422): the take binds the track-scoped
    /// lane (`region_id == 0`) instead of native audio regions.
    #[serde(default)]
    pub lane: bool,
    /// Beat span filled by the refresh seam via the core's tempo map
    /// (not carried by the comping snapshot JSON); the MIDI attach
    /// rule overlap-tests against clip beat spans.
    #[serde(default, skip)]
    pub start_beat: f32,
    #[serde(default, skip)]
    pub end_beat: f32,
    #[serde(default)]
    pub segments: Vec<CompSegment>,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct CompingSnapshot {
    #[serde(default)]
    takes: Vec<CompTake>,
    #[serde(default)]
    current_comp: Vec<CompSegment>,
}

/// Parses `comping_snapshot_json()` once per poll tick, tolerating the
/// empty-state default (`{"takes":[],"current_comp":[]}`). Each
/// `current_comp` segment is distributed onto the take it names (sorted
/// by start); segments naming an unknown take drop, matching the core's
/// audit invariant that every segment's take exists.
pub fn try_parse_comping_takes(json: &str) -> Result<Vec<CompTake>, serde_json::Error> {
    let mut snapshot = serde_json::from_str::<CompingSnapshot>(json)?;
    for take in snapshot.takes.iter_mut() {
        take.segments = snapshot
            .current_comp
            .iter()
            .filter(|segment| segment.take_id == take.id && segment.len > 0)
            .copied()
            .collect();
        take.segments.sort_by_key(|segment| segment.start);
    }
    Ok(snapshot.takes)
}

/// The raw `current_comp` segments of a snapshot (empty on malformed
/// input), for callers that need every boundary, not per-take rows.
pub fn parse_comping_segments(json: &str) -> Vec<CompSegment> {
    serde_json::from_str::<CompingSnapshot>(json)
        .map(|snapshot| snapshot.current_comp)
        .unwrap_or_default()
}

/// Sample range a comp-lane drag commits: the sorted anchor/current beats
/// converted through the same beat→sample mapping the clip uses, clamped
/// into the take's span (the core refuses anything outside it). `None`
/// for a zero-length drag (a click is resolved separately by
/// [`comp_click_range`]) or an empty take span.
pub fn comp_drag_range(
    anchor_beat: f32,
    current_beat: f32,
    take_start: u64,
    take_end: u64,
    beats_to_samples: impl Fn(f64) -> u64,
) -> Option<(u64, u64)> {
    if take_end <= take_start || !anchor_beat.is_finite() || !current_beat.is_finite() {
        return None;
    }
    let a = beats_to_samples(f64::from(anchor_beat.max(0.0)));
    let b = beats_to_samples(f64::from(current_beat.max(0.0)));
    let start = a.min(b).max(take_start);
    let end = a.max(b).min(take_end);
    (end > start).then_some((start, end))
}

/// Sample range a lane *click* (press-release without drag) commits —
/// Cubase lane-click parity, and the card's per-segment SWIPE semantics
/// narrowed to the click point: from the pressed sample to the next
/// segment boundary (the smallest segment end past the press, capped by
/// the take end). `None` when the press sits at/after the last boundary
/// or outside the take span.
pub fn comp_click_range(
    press_beat: f32,
    segments: &[CompSegment],
    take_start: u64,
    take_end: u64,
    beats_to_samples: impl Fn(f64) -> u64,
) -> Option<(u64, u64)> {
    if take_end <= take_start || !press_beat.is_finite() {
        return None;
    }
    let press = beats_to_samples(f64::from(press_beat.max(0.0)));
    if press < take_start || press >= take_end {
        return None;
    }
    let end = segments
        .iter()
        .map(CompSegment::end)
        .filter(|end| *end > press)
        .min()
        .map(|end| end.min(take_end))?;
    (end > press).then_some((press, end))
}

/// Crossfade a swipe should carry: the segment containing `start` owns the
/// boundary character (the card passes its clicked segment's crossfade);
/// failing that, the first overlapping segment; failing that, none. The
/// core refuses a crossfade longer than the range, so cap it here.
pub fn comp_crossfade_for_range(segments: &[CompSegment], start: u64, end: u64) -> u32 {
    if end <= start {
        return 0;
    }
    let covering = segments
        .iter()
        .find(|segment| start >= segment.start && start < segment.end())
        .or_else(|| {
            segments
                .iter()
                .find(|segment| segment.start < end && segment.end() > start)
        });
    let cap = (end - start).min(u64::from(u32::MAX)) as u32;
    covering.map_or(0, |segment| segment.crossfade_samples.min(cap))
}

/// Whether `[start, end)` already belongs entirely to `take_id` (the
/// card disables those SWIPE buttons; the canvas gesture no-ops instead
/// of recording a history entry that changes nothing).
pub fn comp_range_fully_owned(
    segments: &[CompSegment],
    take_id: u32,
    start: u64,
    end: u64,
) -> bool {
    if end <= start {
        return true;
    }
    let mut cursor = start;
    let mut owned: Vec<&CompSegment> = segments
        .iter()
        .filter(|segment| segment.take_id == take_id && segment.len > 0)
        .collect();
    owned.sort_by_key(|segment| segment.start);
    for segment in owned {
        if segment.start > cursor {
            break;
        }
        cursor = cursor.max(segment.end());
        if cursor >= end {
            return true;
        }
    }
    cursor >= end
}

pub fn parse_comping_takes(json: &str) -> Vec<CompTake> {
    try_parse_comping_takes(json).unwrap_or_default()
}

/// The active comp's crossfade as a normalized 0..1 value (the
/// engine stores samples; `set_comp_crossfade_normalized` maps
/// normalized * 4096), so the UI slider can seed from the engine
/// instead of echoing attempts. `None` when no comp segment exists.
pub fn parse_comping_crossfade(json: &str) -> Option<f32> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let samples = value
        .get("current_comp")?
        .as_array()?
        .first()?
        .get("crossfade_samples")?
        .as_u64()?;
    Some((samples as f32 / 4096.0).clamp(0.0, 1.0))
}

/// A persisted track stack. `member_track_ids` is sorted ascending by the
/// engine boundary, so paths that want members in selected order should sort
/// again or iterate the arrangement selection directly.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct TrackStack {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub member_track_ids: Vec<u32>,
    #[serde(default = "one")]
    pub master_gain: f32,
    #[serde(default)]
    pub collapsed: bool,
    /// Folder-track mute/solo state mirrored from the Core stack table.
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub solo: bool,
}

fn one() -> f32 {
    1.0
}

/// Parse `track_stacks_json()` once at a time the UI needs the current
/// arrangement; kept in `ui_shared` so the canvas, the routing page, and any
/// inset surface share the same source of truth.
pub fn parse_track_stacks(json: &str) -> Vec<TrackStack> {
    serde_json::from_str::<Vec<TrackStack>>(json).unwrap_or_default()
}

/// A visible arrangement clip. Audio clips carry their native region id;
/// synthesized MIDI clips carry a negative id and `midi == true` so region
/// mutations are never offered for them.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct ArrangeClip {
    pub id: i32,
    pub name: String,
    pub start_beat: f32,
    pub length_beats: f32,
    pub midi: bool,
    /// Half-open range of native MIDI note onsets in this clip.
    pub midi_onsets: Option<(u64, u64)>,
    /// Sync group the clip moves with; 0 means it moves alone. Drives the
    /// `move_region_sync_group` engine call.
    pub sync_group: u32,
    /// Trim window as fractions of the source (0..1), as published by the
    /// layout and consumed by `set_region_trim`. Full clip is 0..1.
    pub trim_start: f32,
    pub trim_end: f32,
    /// Reversed playback; flips the waveform peak mapping as the arrangement dock does
    /// dock, and gates trim handles to Audio/Vocal lanes at draw time.
    pub reverse: bool,
    /// Fade in/out as fractions of the clip length (0..1), as published
    /// by the layout and consumed by `set_region_fades`.
    pub fade_in: f32,
    pub fade_out: f32,
    /// Per-edge fade curve shapes (0=Linear, 1=SCurve, 2=Exponential,
    /// 3=EqualPower), as published by the layout.
    pub fade_in_shape: u8,
    pub fade_out_shape: u8,
    /// Playback speed ratio (0.25–4×, engine range is 0.5–2×).
    pub warp_ratio: f64,
    /// Whether warp preserves pitch (WSOLA).
    pub pitch_preserve_warp: bool,
    /// Clip gain (linear, 0..2), consumed by `set_region_gain`.
    pub gain: f32,
    /// Clip pitch offset in semitones, from the engine layout.
    pub pitch_semitones: f32,
    /// Loop count from the engine layout.
    pub loop_count: u32,
    /// Region mute; the mute tool and inspector toggle it through
    /// `set_region_muted`.
    pub muted: bool,
    /// Region lock; the lock tool toggles it and the engine refuses
    /// every edit on a locked clip (move, trim, delete, scalar edits).
    pub locked: bool,
    /// Warp markers (source sample, timeline sample relative to the
    /// region start). Source coordinates live in the media domain
    /// (0..source_length); timeline coordinates in project samples
    /// (0..one playback pass). The warp tool edits them through
    /// `set_region_warp_markers`; playback honors them through the
    /// spectral stretch path.
    pub warp_markers: Vec<(u64, u64)>,
    /// The trim window's length in source (media) samples, the domain
    /// of the warp markers' source coordinates. Zero means unknown.
    pub source_length: u64,
    /// Transient hitpoints in this clip's source window, as source
    /// (media-domain) samples sorted ascending. The layout JSON does
    /// not publish them (the hitpoint mirror is Core-side only), so
    /// the parser leaves this empty and the refresh path attaches
    /// the core mirror via [`attach_region_hitpoints`]; the draw and
    /// pointer layers read the attached set.
    #[serde(default)]
    pub hitpoints: Vec<u64>,
    /// Source (media-domain) sample where this clip's trim window
    /// starts, as published by the layout. Hitpoint source samples
    /// are absolute in the media domain, so timeline conversion
    /// subtracts this offset.
    #[serde(default)]
    pub source_offset: u64,
    /// The source media's native sample rate (0 = unknown / same as
    /// the project rate). Hitpoint conversion divides it by the
    /// project rate to get source frames per timeline frame.
    #[serde(default)]
    pub source_sample_rate: f64,
    /// Comp takes whose regions include this clip, with their comp
    /// segments attached. The layout JSON carries no comping, so the
    /// parser leaves this empty and the refresh path attaches the
    /// snapshot takes via [`attach_comp_takes`]; the arrange canvas
    /// draws one sub-lane per take inside the clip and hit-tests the
    /// drag-to-swipe gesture against them. Empty means no comp exists
    /// for this clip and no lane gesture can engage.
    #[serde(default)]
    pub comp_takes: Vec<CompTake>,
}

/// Source frames per timeline frame for hitpoint conversion:
/// `source_rate / timeline_rate`. `None` when either rate is not a
/// positive finite value (callers fall back to the
/// source-length/timeline-span ratio, then to 1.0).
pub fn hitpoint_spf(source_sample_rate: f64, timeline_sample_rate: f64) -> Option<f64> {
    if source_sample_rate.is_finite()
        && timeline_sample_rate.is_finite()
        && source_sample_rate > 0.0
        && timeline_sample_rate > 0.0
    {
        let spf = source_sample_rate / timeline_sample_rate;
        if spf.is_finite() && spf > 0.0 {
            return Some(spf);
        }
    }
    None
}

/// Timeline-relative offset (project samples from the clip's single
/// pass start) for a hitpoint source sample. `None` when the source
/// sample is not strictly inside the trim window's start (the
/// interior rule the core mirror enforces) or `spf` is unusable.
pub fn hitpoint_timeline_offset(
    source_sample: u64,
    source_offset: u64,
    source_window: u64,
    spf: f64,
) -> Option<u64> {
    if !spf.is_finite() || spf <= 0.0 || source_window == 0 {
        return None;
    }
    let end = source_offset.checked_add(source_window)?;
    if source_sample <= source_offset || source_sample >= end {
        return None;
    }
    let offset = ((source_sample - source_offset) as f64 / spf).round();
    if !offset.is_finite() || offset < 0.0 {
        return None;
    }
    Some(offset as u64)
}

/// Inverse of [`hitpoint_timeline_offset`]: the source sample living
/// at a timeline-relative offset (project samples). `None` when
/// `spf` is unusable.
pub fn hitpoint_source_sample(timeline_offset: u64, source_offset: u64, spf: f64) -> Option<u64> {
    if !spf.is_finite() || spf <= 0.0 {
        return None;
    }
    let rel = (timeline_offset as f64 * spf).round();
    if !rel.is_finite() || rel < 0.0 {
        return None;
    }
    source_offset.checked_add(rel as u64)
}

/// Clamps a desired hitpoint source sample into the interior of the
/// trim window (`source_offset + 1 .. source_offset +
/// source_window - 1`) and strictly between its neighbours. `None`
/// when the window or the neighbour gap admits no interior sample
/// (a dense clip simply refuses the move).
pub fn clamp_hitpoint_source(
    desired: u64,
    source_offset: u64,
    source_window: u64,
    previous: Option<u64>,
    next: Option<u64>,
) -> Option<u64> {
    let lower = source_offset
        .checked_add(1)?
        .max(previous.and_then(|p| p.checked_add(1)).unwrap_or(0));
    let upper = source_offset
        .checked_add(source_window)?
        .checked_sub(1)?
        .min(next.and_then(|n| n.checked_sub(1)).unwrap_or(u64::MAX));
    if lower > upper {
        return None;
    }
    Some(desired.clamp(lower, upper))
}

/// Attaches Core-mirror hitpoints (source samples keyed by region
/// id) onto parsed clips, sorting and deduplicating each set. The
/// layout JSON carries no hitpoints, so the refresh path builds
/// this map once from `core.hitpoints_json()` and attaches it here
/// instead of querying the core per clip per frame at paint time.
pub fn attach_region_hitpoints(
    tracks: &mut [ArrangeTrack],
    hitpoints_by_region: &std::collections::HashMap<u32, Vec<u64>>,
) {
    for track in tracks.iter_mut() {
        for clip in track.clips.iter_mut() {
            if clip.midi || clip.id <= 0 {
                continue;
            }
            match hitpoints_by_region.get(&(clip.id as u32)) {
                Some(sources) => {
                    let mut sources = sources.clone();
                    sources.sort_unstable();
                    sources.dedup();
                    clip.hitpoints = sources;
                }
                None => clip.hitpoints.clear(),
            }
        }
    }
}

/// One arrangement lane reduced to what the timeline draws, plus the
/// mixer state the AmeUI track strips edit.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrangeTrack {
    pub id: u32,
    pub name: String,
    pub kind: String,
    pub color: [u8; 3],
    pub clips: Vec<ArrangeClip>,
    pub volume: f32,
    pub pan: f32,
    pub muted: bool,
    pub solo: bool,
    pub record_armed: bool,
    /// Polarity inversion (ø) persisted in the layout snapshot.
    pub phase_inverted: bool,
    /// Manual track delay in samples (0..=8192), persisted likewise.
    pub delay_samples: u32,
    /// Expression-map entries (keyswitch/articulation map editing).
    pub expression_map: Vec<hirari_core_bridge::project_contracts::ExpressionMapEntry>,
    /// Installed plugin chain: engine plugin-type ids and bypass flags.
    pub plugin_types: Vec<u32>,
    pub plugin_bypass: Vec<bool>,
    /// Volume/pan automation as (beat, value) after sample conversion.
    pub volume_automation: Vec<AutomationPoint>,
    pub pan_automation: Vec<AutomationPoint>,
    /// Persisted plugin-parameter lanes; the AUTO lane cycler addresses
    /// them as lanes 2+ and `set_plugin_automation` writes them back.
    pub plugin_automation: Vec<PluginAutoLane>,
    /// Custom track color from the Core visual mirror
    /// (`track_visuals_json()`), packed unpacking of `0x00RRGGBB`. The
    /// native layout JSON carries no color, so this is `None` from the
    /// parser and filled by [`attach_track_visuals`] at refresh time;
    /// `None` means the palette-by-index `color` applies.
    pub visual_color: Option<[u8; 3]>,
    /// Hidden-in-arrange flag from the same Core mirror. Hidden tracks
    /// keep their mixer strip and list rows; only the arrange lanes
    /// drop them (see [`visible_arrange_tracks`]).
    pub hidden: bool,
    /// True when the track is a member of a collapsed Track Stack
    /// (folder). Only the arrange lanes drop it; the full snapshot the
    /// mixer and track lists read keeps the track. Attached at refresh
    /// from `track_stacks_json()` (see [`attach_track_stack_collapse`]).
    pub stack_collapsed: bool,
}

impl ArrangeTrack {
    pub fn is_midi_track(&self) -> bool {
        matches!(self.kind.trim(), "Midi" | "Instrument")
    }

    pub fn accepts_midi_notes(&self) -> bool {
        self.is_midi_track() || self.clips.iter().any(|clip| clip.midi)
    }

    pub fn has_mixed_clips(&self) -> bool {
        self.clips.iter().any(|clip| clip.midi) && self.clips.iter().any(|clip| !clip.midi)
    }

    /// The color lane/header/mixer paint uses: the custom visual color
    /// when the Core mirror carries one, else the palette-by-index
    /// `color` the parser assigned.
    pub fn effective_color(&self) -> [u8; 3] {
        self.visual_color.unwrap_or(self.color)
    }
}

/// Unpacks a `0x00RRGGBB` Core visual color into RGB bytes.
pub fn packed_track_color(packed: u32) -> [u8; 3] {
    [(packed >> 16) as u8, (packed >> 8) as u8, packed as u8]
}

/// Packs RGB bytes into the Core's `0x00RRGGBB` visual color form.
pub fn packed_track_color_of(rgb: [u8; 3]) -> u32 {
    (u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2])
}

/// The fixed arrange context-menu palette: display label plus packed
/// `0x00RRGGBB`. There is no "Default" entry: the Core setter always
/// stores `Some(color)` (0 is valid black, not a sentinel) and no
/// clear-color API exists, so a colored track cannot return to the
/// palette-by-index fallback through the current bridge surface.
pub const TRACK_COLOR_PALETTE: [(&str, u32); 8] = [
    ("Red", 0xE5484D),
    ("Orange", 0xF76B15),
    ("Amber", 0xFFB224),
    ("Green", 0x30A46C),
    ("Teal", 0x12A594),
    ("Blue", 0x0090FF),
    ("Purple", 0x8E4EC6),
    ("Pink", 0xE93D82),
];

/// Parses `track_visuals_json()` into mirror rows. Returns `None`
/// only on a malformed snapshot, like [`try_parse_markers`], so a
/// poll mirror can tell a bad payload apart from an empty snapshot
/// and report it instead of silently dropping every track to its
/// palette/visible defaults.
pub fn try_parse_track_visuals(
    json: &str,
) -> Option<Vec<hirari_core_bridge::project_contracts::TrackVisualContract>> {
    serde_json::from_str(json).ok()
}

/// Parses `track_visuals_json()` into mirror rows. Malformed input
/// yields no rows (the parser's `unwrap_or_default` convention), so a
/// bad payload simply leaves every track at its defaults.
pub fn parse_track_visuals(
    json: &str,
) -> Vec<hirari_core_bridge::project_contracts::TrackVisualContract> {
    try_parse_track_visuals(json).unwrap_or_default()
}

/// Attaches Core-mirror track visuals (custom color + hidden) onto
/// parsed tracks by track id, mirroring [`attach_region_hitpoints`]:
/// the layout JSON carries neither attribute, so the refresh path
/// reads `track_visuals_json()` once and merges it here. Every track
/// resets to the defaults first (palette-by-index color, visible), so
/// re-attaching a snapshot without a row clears stale state. A custom
/// color also overwrites `color`, the field the lane/header/mixer
/// painters already read, keeping one effective color source.
pub fn attach_track_visuals(
    tracks: &mut [ArrangeTrack],
    visuals: &[hirari_core_bridge::project_contracts::TrackVisualContract],
) {
    for track in tracks.iter_mut() {
        track.visual_color = None;
        track.hidden = false;
    }
    for row in visuals {
        if row.validate().is_err() {
            continue;
        }
        let Some(track) = tracks.iter_mut().find(|track| track.id == row.track_id) else {
            continue;
        };
        if let Some(packed) = row.color {
            let rgb = packed_track_color(packed);
            track.visual_color = Some(rgb);
            track.color = rgb;
        }
        track.hidden = row.hidden;
    }
}

/// Attaches the comping snapshot's takes (each already carrying its
/// `current_comp` segments, see [`try_parse_comping_takes`]) onto the
/// clips they comp, mirroring [`attach_track_visuals`]: the layout JSON
/// carries no comping, so the refresh path reads
/// `comping_snapshot_json()` once and merges it here. Every clip resets
/// first, so a take removed in the engine clears its stale sub-lanes.
/// Takes are sorted by id for stable lane order.
///
/// A take attaches to a clip when one of its regions sits on the same
/// track and that region's own clip overlaps this clip in beats: the
/// takes of one comp are sibling regions over the same span (each take
/// carries its own region), so the sub-lanes belong to the whole
/// overlapped span, not to the single region a take happens to name.
/// A region id with no parsed clip on the track attaches nowhere.
pub fn attach_comp_takes(tracks: &mut [ArrangeTrack], takes: &[CompTake]) {
    for track in tracks.iter_mut() {
        // Region spans on this track, keyed by region id, for overlap.
        let spans: Vec<(u32, f32, f32)> = track
            .clips
            .iter()
            .filter(|clip| clip.id > 0)
            .map(|clip| {
                (
                    clip.id as u32,
                    clip.start_beat,
                    clip.start_beat + clip.length_beats.max(0.0),
                )
            })
            .collect();
        for clip in track.clips.iter_mut() {
            // MIDI span clips (synthetic ids <= 0) attach LANE takes
            // (batch 422): lane takes on this track whose beat span
            // overlaps the clip's span. The publish-layer note filter
            // (batch 421) makes their segments audible, so the swipe
            // lanes drawn for them are real, not decorative.
            if clip.midi {
                let clip_end = clip.start_beat + clip.length_beats.max(0.0);
                let mut attached: Vec<CompTake> = takes
                    .iter()
                    .filter(|take| {
                        take.lane
                            && take.regions.first().is_some_and(|region| {
                                region.track_id == track.id && region.region_id == 0
                            })
                            && take.start_beat < clip_end
                            && clip.start_beat < take.end_beat
                    })
                    .cloned()
                    .collect();
                attached.sort_by_key(|take| take.id);
                clip.comp_takes = attached;
                continue;
            }
            if clip.id <= 0 {
                clip.comp_takes.clear();
                continue;
            }
            let clip_end = clip.start_beat + clip.length_beats.max(0.0);
            let mut attached: Vec<CompTake> = takes
                .iter()
                .filter(|take| {
                    take.regions.iter().any(|region| {
                        region.track_id == track.id
                            && spans.iter().any(|(region_id, start, end)| {
                                *region_id == region.region_id
                                    && *start < clip_end
                                    && clip.start_beat < *end
                            })
                    })
                })
                .cloned()
                .collect();
            attached.sort_by_key(|take| take.id);
            clip.comp_takes = attached;
        }
    }
}

/// Reduces an engine track snapshot to the arrangement lanes, preserving
/// their draw order. The mixer keeps the full snapshot; every arrangement
/// lookup and hit target must use this same list so lane indices agree.
/// Bus/Aux tracks never lane, and neither do tracks the user hid in the
/// arrange (Core visual mirror, attached at refresh) or members of a
/// collapsed Track Stack (attached from `track_stacks_json()` at refresh);
/// hidden and collapsed members stay in the full snapshot the mixer and
/// track lists read.
pub fn visible_arrange_tracks(mut tracks: Vec<ArrangeTrack>) -> Vec<ArrangeTrack> {
    tracks.retain(|track| {
        !track.hidden && !track.stack_collapsed && !matches!(track.kind.trim(), "Bus" | "Aux")
    });
    tracks
}

/// Attaches Track Stack collapse state to arranged tracks. Every track
/// resets to visible first, so re-attaching a snapshot after expanding a
/// stack clears its members; a collapsed stack then hides each of its
/// member ids. Non-collapsed stacks leave membership irrelevant here.
pub fn attach_track_stack_collapse(tracks: &mut [ArrangeTrack], stacks: &[TrackStack]) {
    for track in tracks.iter_mut() {
        track.stack_collapsed = false;
    }
    for stack in stacks {
        if !stack.collapsed {
            continue;
        }
        for track in tracks.iter_mut() {
            if stack.member_track_ids.contains(&track.id) {
                track.stack_collapsed = true;
            }
        }
    }
}

/// One automation point in beat space. `curve` is the segment shape
/// from this point to the next (the left point drives its segment, as
/// in the core evaluator); it must round-trip through every commit so
/// editing one point never rewrites the shapes of the others. Legacy
/// layout rows without a `curve` field parse as `Shortcut(0.0)`, the
/// core default for a fresh point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutomationPoint {
    pub beat: f32,
    pub value: f32,
    pub curve: Curve,
}

/// The legacy sigmoid law from the core evaluator: `curve` clamps to
/// [-1, 1], the eased amount clamps to [0, 1].
fn shaped_amount(amount: f32, curve: f32) -> f32 {
    let curve = curve.clamp(-1.0, 1.0);
    (amount + curve * amount * (1.0 - amount) * (1.0 - 2.0 * amount)).clamp(0.0, 1.0)
}

fn cubic_bezier_1d(t: f32, p0: f32, p1: f32, p2: f32, p3: f32) -> f32 {
    let mt = 1.0 - t;
    mt * mt * mt * p0 + 3.0 * mt * mt * t * p1 + 3.0 * mt * t * t * p2 + t * t * t * p3
}

/// Cubic Bézier ease mirroring the core evaluator: solve `x(u) ==
/// amount` by 40 bisection steps (control x stays in [0, 1] and
/// non-decreasing, so x(u) is invertible), then evaluate `y(u)`.
fn bezier_raise(p: &[Point; 2], amount: f32) -> f32 {
    let [p0, p1] = *p;
    let amount = amount.clamp(0.0, 1.0);
    if amount <= 0.0 {
        return 0.0;
    }
    if amount >= 1.0 {
        return 1.0;
    }
    let mut low = 0.0f32;
    let mut high = 1.0f32;
    for _ in 0..40 {
        let mid = 0.5 * (low + high);
        let x = cubic_bezier_1d(mid, 0.0, p0.x, p1.x, 1.0);
        if x < amount {
            low = mid;
        } else {
            high = mid;
        }
    }
    let u = 0.5 * (low + high);
    cubic_bezier_1d(u, 0.0, p0.y, p1.y, 1.0).clamp(0.0, 1.0)
}
