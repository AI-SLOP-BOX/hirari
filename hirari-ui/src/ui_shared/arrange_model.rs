//! Backend-neutral arrangement model and timeline geometry.
//!
//! The arranger needs the same facts regardless of windowing backend: which
//! tracks and clips exist, where the ruler's measure lines fall, how long the
//! timeline runs, and how MIDI note runs collapse into visible clips. These
//! Routines are backend-neutral: kept stable so the AmeUI canvas and any
//! tooling consume the same arrangement geometry from one source. Nothing
//! here depends on a UI backend or on a
//! live engine; the engine is reached only through the `samples_to_beats`
//! closure passed to [`parse_arrange_tracks`], which keeps the parsers testable.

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
        !track.hidden
            && !track.stack_collapsed
            && !matches!(track.kind.trim(), "Bus" | "Aux")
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

/// Parses the engine repeat-section snapshot, dropping invalid
/// rows (non-finite, inverted, or zero-id). Returns None only
/// on a malformed snapshot, like [`try_parse_markers`].
pub fn try_parse_repeat_sections(repeat_json: &str) -> Option<Vec<ArrangeRepeatSection>> {
    #[derive(Deserialize)]
    struct RepeatLayout {
        id: u32,
        start_beat: f64,
        end_beat: f64,
    }
    let sections = serde_json::from_str::<Vec<RepeatLayout>>(repeat_json).ok()?;
    let mut sections = sections
        .into_iter()
        .filter(|section| {
            section.id != 0
                && section.start_beat.is_finite()
                && section.start_beat >= 0.0
                && section.end_beat.is_finite()
                && section.end_beat > section.start_beat
        })
        .map(|section| ArrangeRepeatSection {
            id: section.id,
            start_beat: section.start_beat,
            end_beat: section.end_beat,
        })
        .collect::<Vec<_>>();
    sections.sort_by(|a, b| {
        a.start_beat
            .total_cmp(&b.start_beat)
            .then_with(|| a.end_beat.total_cmp(&b.end_beat))
            .then_with(|| a.id.cmp(&b.id))
    });
    Some(sections)
}

/// One custom drum-lane name override mirrored from the
/// engine (batch 602): the label shown for a drum pitch.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrangeDrumLaneName {
    pub pitch: u8,
    pub name: String,
}

/// Parses the engine drum-lane-name snapshot, dropping
/// invalid rows. Returns None only on a malformed snapshot,
/// like [`try_parse_markers`].
pub fn try_parse_drum_lane_names(lanes_json: &str) -> Option<Vec<ArrangeDrumLaneName>> {
    #[derive(Deserialize)]
    struct LaneLayout {
        pitch: u8,
        name: String,
    }
    let lanes = serde_json::from_str::<Vec<LaneLayout>>(lanes_json).ok()?;
    let mut lanes = lanes
        .into_iter()
        .filter(|lane| !lane.name.trim().is_empty() && lane.name.chars().count() <= 64)
        .map(|lane| ArrangeDrumLaneName {
            pitch: lane.pitch,
            name: lane.name.trim().to_owned(),
        })
        .collect::<Vec<_>>();
    lanes.sort_by_key(|lane| lane.pitch);
    lanes.dedup_by_key(|lane| lane.pitch);
    Some(lanes)
}

pub fn parse_markers(markers_json: &str) -> Vec<ArrangeMarker> {
    try_parse_markers(markers_json).unwrap_or_default()
}

/// Parses the engine groove-template snapshot (`grooves_json()`),
/// dropping invalid rows, mirroring [`try_parse_markers`]; malformed
/// JSON yields `None` so a poll mirror keeps its last good state.
/// Templates come back sorted by id (the engine's storage order) so
/// cyclers walk them deterministically.
pub fn try_parse_grooves(
    grooves_json: &str,
) -> Option<Vec<hirari_core_bridge::project_contracts::GrooveMapContract>> {
    let mut grooves = serde_json::from_str::<
        Vec<hirari_core_bridge::project_contracts::GrooveMapContract>,
    >(grooves_json)
    .ok()?;
    grooves.retain(|groove| groove.id != 0 && groove.validate().is_ok());
    grooves.sort_by_key(|groove| groove.id);
    Some(grooves)
}

/// One persisted arranger section as the UI sees it: beats, not samples.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrangeSection {
    pub id: u32,
    pub name: String,
    pub start_beat: f32,
    pub end_beat: f32,
}

/// Parses the engine arranger-section snapshot into beat-space segments,
/// dropping invalid rows.
pub fn try_parse_arranger_sections(
    sections_json: &str,
    samples_to_beats: impl Fn(u64) -> f64,
) -> Option<Vec<ArrangeSection>> {
    #[derive(Deserialize)]
    struct SectionLayout {
        id: u32,
        name: String,
        start_sample: u64,
        end_sample: u64,
    }
    let sections = serde_json::from_str::<Vec<SectionLayout>>(sections_json).ok()?;
    Some(
        sections
            .into_iter()
            .filter(|section| section.id != 0 && section.end_sample > section.start_sample)
            .map(|section| {
                let start_beat = samples_to_beats(section.start_sample);
                let end_beat = samples_to_beats(section.end_sample);
                ArrangeSection {
                    id: section.id,
                    name: section.name,
                    start_beat: start_beat.max(0.0) as f32,
                    end_beat: end_beat.max(0.0) as f32,
                }
            })
            .collect(),
    )
}

pub fn parse_arranger_sections(
    sections_json: &str,
    samples_to_beats: impl Fn(u64) -> f64,
) -> Vec<ArrangeSection> {
    try_parse_arranger_sections(sections_json, samples_to_beats).unwrap_or_default()
}

/// The furthest clip end across all lanes, used to size the timeline.
pub fn last_clip_end(tracks: &[ArrangeTrack]) -> f32 {
    tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .map(|clip| clip.start_beat + clip.length_beats.max(0.0))
        .filter(|end| end.is_finite())
        .fold(0.0f32, f32::max)
}

/// Zoom limits, matching the toolbar buttons (×/÷1.25 per step).
/// Fit-to-width is zoom 1.0; zooming out past fit would only leave empty
/// space, so the floor is 1.0 rather than 0.25.
pub const ARRANGE_ZOOM_MIN: f32 = 1.0;
pub const ARRANGE_ZOOM_MAX: f32 = 8.0;

/// Pixel layout of one arrangement canvas. Zoom 1.0 fits the whole

#[path = "arrange_canvas_model.rs"]
mod canvas_model;
pub use canvas_model::*;

#[cfg(test)]
mod comp_lane_tests {
    use super::*;

    fn fixture_snapshot() -> &'static str {
        r#"{"takes":[
            {"id":1,"name":"A","start_sample":0,"end_sample":4800,"regions":[{"track_id":7,"region_id":11}]},
            {"id":2,"name":"B","start_sample":0,"end_sample":4800,"regions":[{"track_id":7,"region_id":12}]}
        ],"current_comp":[
            {"take_id":1,"start":0,"len":2400,"crossfade_samples":120},
            {"take_id":1,"start":2400,"len":2400,"crossfade_samples":240}
        ]}"#
    }

    #[test]
    fn comping_snapshot_distributes_segments_and_regions_onto_takes() {
        let takes = try_parse_comping_takes(fixture_snapshot()).expect("fixture parses");
        assert_eq!(takes.len(), 2);
        assert_eq!(
            takes[0].regions,
            vec![CompTakeRegion {
                track_id: 7,
                region_id: 11
            }]
        );
        assert_eq!(
            takes[0].segments,
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 2400,
                    crossfade_samples: 120
                },
                CompSegment {
                    take_id: 1,
                    start: 2400,
                    len: 2400,
                    crossfade_samples: 240
                },
            ]
        );
        assert!(takes[1].segments.is_empty());
        // The raw segment list keeps every boundary for click ranges.
        assert_eq!(parse_comping_segments(fixture_snapshot()).len(), 2);
        assert!(parse_comping_segments("not json").is_empty());
    }

    #[test]
    fn attach_comp_takes_links_by_region_and_resets_stale_rows() {
        let takes = try_parse_comping_takes(fixture_snapshot()).expect("fixture parses");
        let clip = |id: i32, start_beat: f32| ArrangeClip {
            id,
            name: String::new(),
            start_beat,
            length_beats: 4.0,
            midi: false,
            midi_onsets: None,
            sync_group: 0,
            trim_start: 0.0,
            trim_end: 1.0,
            reverse: false,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: false,
            gain: 1.0,
            pitch_semitones: 0.0,
            loop_count: 1,
            muted: false,
            locked: false,
            warp_markers: Vec::new(),
            source_length: 0,
            hitpoints: Vec::new(),
            source_offset: 0,
            source_sample_rate: 0.0,
            comp_takes: vec![takes[0].clone()],
        };
        let mut tracks = vec![ArrangeTrack {
            id: 7,
            name: "Vox".into(),
            kind: "Audio".into(),
            color: track_color(0),
            clips: vec![clip(11, 0.0), clip(99, 8.0)],
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            record_armed: false,
            phase_inverted: false,
            delay_samples: 0,
            expression_map: Vec::new(),
            plugin_types: Vec::new(),
            plugin_bypass: Vec::new(),
            volume_automation: Vec::new(),
            pan_automation: Vec::new(),
            plugin_automation: Vec::new(),
            visual_color: None,
            hidden: false,
            stack_collapsed: false,
        }];
        attach_comp_takes(&mut tracks, &takes);
        let first = &tracks[0].clips[0];
        // Take 1's region 11 is this clip; take 2's region 12 has no
        // parsed clip here, so only take 1 (with its segments) attaches.
        assert_eq!(first.comp_takes.len(), 1);
        assert_eq!(first.comp_takes[0].id, 1);
        assert_eq!(first.comp_takes[0].segments.len(), 2);
        // The far clip overlaps no take region: stale preset row cleared.
        assert!(tracks[0].clips[1].comp_takes.is_empty());
        // Re-attaching an empty snapshot clears everything.
        attach_comp_takes(&mut tracks, &[]);
        assert!(tracks[0].clips[0].comp_takes.is_empty());
    }

    #[test]
    fn attach_comp_takes_links_lane_takes_to_midi_clips_by_track_and_span() {
        // Batch 422: lane takes (region_id == 0) attach to MIDI span
        // clips on their track when beat spans overlap; audio takes
        // never attach to MIDI clips and lane takes never attach to
        // audio clips.
        let lane_take = |id: u32, track_id: u32, start_beat: f32, end_beat: f32| CompTake {
            id,
            name: format!("MIDI Pass {id}"),
            start_sample: 0,
            end_sample: 0,
            regions: vec![CompTakeRegion {
                track_id,
                region_id: 0,
            }],
            lane: true,
            start_beat,
            end_beat,
            segments: Vec::new(),
        };
        let audio_take = CompTake {
            id: 9,
            name: "Audio Take".into(),
            start_sample: 0,
            end_sample: 0,
            regions: vec![CompTakeRegion {
                track_id: 7,
                region_id: 11,
            }],
            lane: false,
            start_beat: 0.0,
            end_beat: 4.0,
            segments: Vec::new(),
        };
        let clip = |id: i32, midi: bool, start_beat: f32| ArrangeClip {
            id,
            name: String::new(),
            start_beat,
            length_beats: 4.0,
            midi,
            midi_onsets: None,
            sync_group: 0,
            trim_start: 0.0,
            trim_end: 1.0,
            reverse: false,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: false,
            gain: 1.0,
            pitch_semitones: 0.0,
            loop_count: 1,
            muted: false,
            locked: false,
            warp_markers: Vec::new(),
            source_length: 0,
            hitpoints: Vec::new(),
            source_offset: 0,
            source_sample_rate: 0.0,
            comp_takes: Vec::new(),
        };
        let mut tracks = vec![ArrangeTrack {
            id: 7,
            name: "Keys".into(),
            kind: "Midi".into(),
            color: track_color(0),
            clips: vec![
                clip(-1, true, 0.0),
                clip(11, false, 0.0),
                clip(-2, true, 16.0),
            ],
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            record_armed: false,
            phase_inverted: false,
            delay_samples: 0,
            expression_map: Vec::new(),
            plugin_types: Vec::new(),
            plugin_bypass: Vec::new(),
            volume_automation: Vec::new(),
            pan_automation: Vec::new(),
            plugin_automation: Vec::new(),
            visual_color: None,
            hidden: false,
            stack_collapsed: false,
        }];
        let takes = vec![
            lane_take(1, 7, 0.0, 4.0),
            lane_take(2, 7, 8.0, 12.0),
            lane_take(3, 9, 0.0, 4.0),
            audio_take,
        ];
        attach_comp_takes(&mut tracks, &takes);
        let midi_clip = &tracks[0].clips[0];
        assert_eq!(
            midi_clip
                .comp_takes
                .iter()
                .map(|take| take.id)
                .collect::<Vec<_>>(),
            vec![1],
            "only the overlapping same-track lane take attaches to the MIDI span"
        );
        let audio_clip = &tracks[0].clips[1];
        assert_eq!(
            audio_clip
                .comp_takes
                .iter()
                .map(|take| take.id)
                .collect::<Vec<_>>(),
            vec![9],
            "audio clip keeps only its region-linked audio take"
        );
        assert!(
            tracks[0].clips[2].comp_takes.is_empty(),
            "non-overlapping MIDI span attaches nothing"
        );
    }

    #[test]
    fn comp_lane_drag_and_click_ranges_clamp_and_expand() {
        let to_samples = |beat: f64| (beat * 2400.0) as u64;
        let segments = vec![
            CompSegment {
                take_id: 1,
                start: 0,
                len: 2400,
                crossfade_samples: 120,
            },
            CompSegment {
                take_id: 1,
                start: 2400,
                len: 2400,
                crossfade_samples: 240,
            },
        ];
        // Right-to-left drag sorts the ends (1 beat..2 beats).
        assert_eq!(
            comp_drag_range(2.0, 1.0, 0, 4800, to_samples),
            Some((2400, 4800))
        );
        // Drag ends clamp into the take span.
        assert_eq!(
            comp_drag_range(0.5, 9.0, 1200, 3600, to_samples),
            Some((1200, 3600))
        );
        // Zero-length drag has no range (the canvas treats it as a click).
        assert_eq!(comp_drag_range(1.0, 1.0, 0, 4800, to_samples), None);
        // Click mid-segment assigns press..next boundary, card parity.
        assert_eq!(
            comp_click_range(0.25, &segments, 0, 4800, to_samples),
            Some((600, 2400))
        );
        assert_eq!(
            comp_click_range(1.5, &segments, 0, 4800, to_samples),
            Some((3600, 4800))
        );
        // Click at the comp end has no following boundary.
        assert_eq!(comp_click_range(2.0, &segments, 0, 4800, to_samples), None);
        // Crossfade comes from the segment containing the range start,
        // capped to the range length the core will accept.
        assert_eq!(comp_crossfade_for_range(&segments, 2500, 4800), 240);
        assert_eq!(comp_crossfade_for_range(&segments, 100, 200), 100);
        assert_eq!(comp_crossfade_for_range(&segments, 4800, 4800), 0);
        // Already-owned ranges are no-ops, partial ranges are not.
        assert!(comp_range_fully_owned(&segments, 1, 0, 4800));
        assert!(comp_range_fully_owned(&segments, 1, 100, 200));
        assert!(!comp_range_fully_owned(&segments, 2, 0, 4800));
        assert!(comp_range_fully_owned(&segments, 1, 2000, 2600));
    }

    #[test]
    fn comp_take_rows_partition_the_clip_body_and_gate_short_rows() {
        // One 376px lane: the clip body caps at 42px, so two takes get
        // 21px rows and a press lands on exactly one of them.
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 128.0, 1, 1.0, 0.0);
        let (lane_top, lane_height) = geometry.clip_lane(0, false, false);
        let rows = geometry.comp_take_rows(lane_top, lane_height, 2);
        assert_eq!(rows.len(), 2);
        assert!((rows[0].1 - 21.0).abs() < 0.01);
        assert!((rows[1].0 - (rows[0].0 + rows[0].1)).abs() < 0.01);
        let y0 = rows[0].0 + rows[0].1 / 2.0;
        let y1 = rows[1].0 + rows[1].1 / 2.0;
        assert_eq!(geometry.comp_take_at(lane_top, lane_height, 2, y0), Some(0));
        assert_eq!(geometry.comp_take_at(lane_top, lane_height, 2, y1), Some(1));
        assert_eq!(
            geometry.comp_take_at(lane_top, lane_height, 2, lane_top),
            None
        );
        // A 16px body split three ways drops below the 8px hit-test floor.
        assert_eq!(
            geometry.comp_take_at(lane_top, 20.0, 3, lane_top + 8.0),
            None
        );
        assert_eq!(geometry.comp_take_at(lane_top, lane_height, 0, y0), None);
    }
}

#[cfg(test)]
mod track_visuals_parse_tests {
    use super::*;

    #[test]
    fn try_parse_track_visuals_distinguishes_failure_from_empty() {
        assert!(try_parse_track_visuals("not json").is_none());
        assert!(try_parse_track_visuals("[]").is_some_and(|rows| rows.is_empty()));
        let rows = try_parse_track_visuals(r#"[{"track_id":2,"hidden":true}]"#)
            .expect("fixture must parse");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].track_id, 2);
        assert!(rows[0].hidden);
        // The legacy wrapper keeps its unwrap-to-empty contract.
        assert!(parse_track_visuals("not json").is_empty());
    }
}
