//! Arrange-model canvas hit-testing, trim-edge selection, piano roll
//! geometry and note lookup tables; split out of arrange_model.rs.
use super::*;
use hirari_core_bridge::mpe::{NoteExpressionParameter, NoteExpressionPoint};

/// Minimum comp-take row height (px) for the drag-to-swipe gesture to
/// engage. Rows are always *drawn* (see
/// [`ArrangeCanvasGeometry::comp_take_rows`]); below this height they
/// are paint-only and presses keep their clip meaning.
pub const COMP_TAKE_MIN_ROW_PX: f32 = 8.0;

/// timeline into the slot (the FIT zoom); higher zoom shows a
/// window of it scrolled by `scroll_beats`. The draw step stays a pure
/// function of this struct.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrangeCanvasGeometry {
    /// Horizontal scale: canvas pixels per beat.
    pub px_per_beat: f32,
    /// Height of the measure/marker ruler band at the top.
    pub ruler_height: f32,
    /// Height of one track lane below the ruler.
    pub lane_height: f32,
    /// Beat step for the faint grid lines (`visible-beat-step`).
    pub beat_step: f32,
    /// Left edge of the visible window, in beats (clamped).
    pub scroll_beats: f32,
    /// Width of the lane-header column, scaled with the canvas up to 230px.
    pub header_width: f32,
}

impl ArrangeCanvasGeometry {
    /// Canvas x of a beat, in canvas-local pixels. Beats outside the
    /// visible window map off-canvas (negative or past the width) and are
    /// clipped by the renderer; they are not clamped to the edges.
    pub fn x_for_beat(&self, beat: f32) -> f32 {
        self.header_width + (beat - self.scroll_beats) * self.px_per_beat
    }

    /// Beat at a canvas x (click-to-seek inverse of [`Self::x_for_beat`]).
    /// A zero scale (never drawn / collapsed canvas) seeks to beat 0.
    pub fn beat_for_x(&self, x: f32) -> f32 {
        if self.px_per_beat > 0.0 && x.is_finite() {
            ((x - self.header_width) / self.px_per_beat + self.scroll_beats).max(0.0)
        } else {
            0.0
        }
    }

    /// Local left/top offsets and size of the M/S/arm targets within a lane.
    pub fn track_control_rect(&self, index: usize) -> (f64, f64, f64) {
        let size = match self.header_width {
            width if width >= 175.0 => 18.0_f64,
            width if width >= 145.0 => 16.0,
            _ => 12.0,
        };
        let size = size.min((f64::from(self.lane_height) - 2.0).max(0.0));
        let left = f64::from(self.header_width) - (3.0 * size + 14.0) + index as f64 * (size + 3.0);
        let top = (f64::from(self.lane_height) - size) * 0.5;
        (left, top, size)
    }

    /// Audio sits above MIDI on a mixed track so both remain selectable.
    pub fn clip_lane(&self, lane: usize, mixed: bool, midi: bool) -> (f32, f32) {
        let top = self.y_for_lane(lane);
        if mixed {
            // Keep the two clip rows together when a sparse project has
            // much more vertical space than a clip body can use.
            let half = (self.lane_height / 2.0).min(46.0);
            let top = top + (self.lane_height - 2.0 * half) / 2.0;
            (if midi { top + half } else { top }, half)
        } else {
            (top, self.lane_height)
        }
    }

    /// Sub-lane rows for a clip's comp takes inside its clip body:
    /// `(top, height)` in canvas-local pixels, one row per take in take
    /// order, partitioning the same centered body rect the painter and
    /// [`clip_body_rect`] use (`(lane_height - 4).clamp(2, 42)`).
    /// Rows are drawn at whatever height the partition yields — a lane
    /// too short for the take count still paints hairline rows — but
    /// the drag gesture hit-tests only rows at least
    /// [`COMP_TAKE_MIN_ROW_PX`] tall (see [`Self::comp_take_at`]), so a
    /// squashed lane stays a plain clip instead of a minefield.
    pub fn comp_take_rows(
        &self,
        lane_top: f32,
        lane_height: f32,
        take_count: usize,
    ) -> Vec<(f32, f32)> {
        if take_count == 0
            || !lane_top.is_finite()
            || !lane_height.is_finite()
            || lane_height <= 0.0
        {
            return Vec::new();
        }
        let body_height = (lane_height - 4.0).clamp(2.0, 42.0);
        let body_top = lane_top + (lane_height - body_height) / 2.0;
        let row_height = body_height / take_count as f32;
        (0..take_count)
            .map(|index| (body_top + index as f32 * row_height, row_height))
            .collect()
    }

    /// Index of the comp-take row under canvas-local `y`, or `None` when
    /// no take row is there — or when the rows are shorter than
    /// [`COMP_TAKE_MIN_ROW_PX`], in which case the press must fall
    /// through to the ordinary clip gestures (move/trim/select).
    pub fn comp_take_at(
        &self,
        lane_top: f32,
        lane_height: f32,
        take_count: usize,
        y: f32,
    ) -> Option<usize> {
        if !y.is_finite() {
            return None;
        }
        let rows = self.comp_take_rows(lane_top, lane_height, take_count);
        if rows
            .first()
            .is_some_and(|(_, height)| *height < COMP_TAKE_MIN_ROW_PX)
        {
            return None;
        }
        rows.iter()
            .position(|(top, height)| y >= *top && y < top + height)
    }

    pub fn midi_pencil_pitch(&self, lane: usize, track: &ArrangeTrack, y: f32) -> Option<u8> {
        if !track.accepts_midi_notes() {
            return None;
        }
        let (top, height) = self.clip_lane(lane, track.has_mixed_clips(), true);
        if !(top..top + height).contains(&y) {
            return None;
        }
        let fraction = (y - top) / height;
        Some((84.0 - fraction * 36.0).round() as u8)
    }

    /// Top y of a lane, in canvas-local pixels.
    pub fn y_for_lane(&self, lane: usize) -> f32 {
        self.ruler_height + lane as f32 * self.lane_height
    }
}

/// Derives the canvas layout for a `width` x `height` slot showing
/// `timeline_end_beats` beats across `lane_count` lanes at `zoom`, scrolled
/// to `scroll_beats`. Zoom and scroll are clamped to what the canvas can
/// show; degenerate sizes yield a zeroed layout rather than NaNs, so a
/// collapsed window is safe.
pub fn arrange_canvas_geometry(
    width: f32,
    height: f32,
    timeline_end_beats: f32,
    lane_count: usize,
    zoom: f32,
    scroll_beats: f32,
) -> ArrangeCanvasGeometry {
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
    let zoom = if zoom.is_finite() {
        zoom.clamp(ARRANGE_ZOOM_MIN, ARRANGE_ZOOM_MAX)
    } else {
        1.0
    };
    // The timeline area starts after the lane-header column.
    let header_width = (width * 0.21).round().clamp(90.0, 230.0).min(width);
    let timeline_width = (width - header_width).max(0.0);
    let px_per_beat = timeline_width / timeline_end * zoom;
    let visible_beats = if px_per_beat > 0.0 {
        timeline_width / px_per_beat
    } else {
        timeline_end
    };
    let max_scroll = (timeline_end - visible_beats).max(0.0);
    let scroll_beats = if scroll_beats.is_finite() {
        scroll_beats.clamp(0.0, max_scroll)
    } else {
        0.0
    };
    let ruler_height = 24.0_f32.min(height);
    let lane_height = if lane_count == 0 {
        0.0
    } else {
        (height - ruler_height).max(0.0) / lane_count as f32
    };
    // Same adaptive step as the arrange dock: at least one beat, and never so
    // many grid lines that they merge into a solid band.
    let beat_step = (4.0 / px_per_beat.max(f32::EPSILON))
        .max(timeline_end / 2048.0)
        .max(1.0)
        .ceil();
    ArrangeCanvasGeometry {
        px_per_beat,
        ruler_height,
        lane_height,
        beat_step,
        scroll_beats,
        header_width,
    }
}

/// The clip under a canvas point, as `(track_id, clip_id)`. Returns `None`
/// in the lane header, ruler band, below the last lane, on empty lane space,
/// or for non-finite coordinates. This is the hit-test half of clip selection:
/// the arrange canvas arms move/trim drags from hits like this one (trim
/// edges via [`trim_edge_at`] below), and the shell committers
/// (`commit_clip_move` / `commit_clip_trim`) commit those drags, so the
/// drag/trim mutations are live in the shell — this pure model helper is
/// hit-testing only.
pub fn clip_at(
    tracks: &[ArrangeTrack],
    geometry: &ArrangeCanvasGeometry,
    x: f32,
    y: f32,
) -> Option<(u32, i32)> {
    if !x.is_finite()
        || !y.is_finite()
        || x < geometry.header_width
        || geometry.lane_height <= 0.0
        || y < geometry.ruler_height
    {
        return None;
    }
    let lane = ((y - geometry.ruler_height) / geometry.lane_height) as usize;
    let track = tracks.get(lane)?;
    let beat = geometry.beat_for_x(x);
    let mixed = track.has_mixed_clips();
    track
        .clips
        .iter()
        .rev()
        .find(|clip| {
            let (top, height) = geometry.clip_lane(lane, mixed, clip.midi);
            (top..top + height).contains(&y)
                && beat >= clip.start_beat
                && beat < clip.start_beat + clip.length_beats
        })
        .map(|clip| (track.id, clip.id))
}

/// Which clip edge a canvas x is on, for trim drags. The dock puts
/// an 8px handle on each edge; here the zones are 6px and only exist when
/// the clip is wide enough to hold both without overlapping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrimEdge {
    Left,
    Right,
}

pub fn trim_edge_at(
    geometry: &ArrangeCanvasGeometry,
    clip: &ArrangeClip,
    x: f32,
) -> Option<TrimEdge> {
    const EDGE_PX: f32 = 6.0;
    let left = geometry.x_for_beat(clip.start_beat);
    let width = clip.length_beats * geometry.px_per_beat;
    if width <= EDGE_PX * 2.0 {
        return None;
    }
    if (x - left).abs() <= EDGE_PX {
        Some(TrimEdge::Left)
    } else if (x - (left + width)).abs() <= EDGE_PX {
        Some(TrimEdge::Right)
    } else {
        None
    }
}

/// One audio device from the engine's device catalog, as the settings
/// UI lists it. `id` is the `select_audio_device` handle.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioDevice {
    pub id: u32,
    pub name: String,
    /// Stable endpoint UID from the native catalog; empty on backends that
    /// do not publish UIDs. Settings persist this rather than `id`, which is
    /// a runtime handle that changes between launches.
    pub uid: String,
}

/// Parses `list_audio_devices_json`; malformed input yields no devices.
pub fn parse_audio_devices(catalog_json: &str) -> Vec<AudioDevice> {
    #[derive(Deserialize)]
    struct DeviceLayout {
        id: u32,
        #[serde(default)]
        name: String,
        #[serde(default)]
        uid: String,
    }
    let Ok(devices) = serde_json::from_str::<Vec<DeviceLayout>>(catalog_json) else {
        return Vec::new();
    };
    devices
        .into_iter()
        .map(|device| AudioDevice {
            id: device.id,
            name: device.name,
            uid: device.uid,
        })
        .collect()
}

/// One audio-library asset from the preview-audio catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryAsset {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub sample_rate: f64,
    pub size_bytes: u64,
}

/// Parses `preview_audio_catalog_json`; malformed input yields no assets.
pub fn parse_preview_catalog(catalog_json: &str) -> Vec<LibraryAsset> {
    #[derive(Deserialize)]
    struct AssetLayout {
        #[serde(default)]
        id: u64,
        #[serde(default)]
        name: String,
        #[serde(default)]
        path: String,
        #[serde(default)]
        sample_rate: f64,
        #[serde(default)]
        size: u64,
    }
    #[derive(Deserialize)]
    struct CatalogLayout {
        #[serde(default)]
        assets: Vec<AssetLayout>,
    }
    let Ok(catalog) = serde_json::from_str::<CatalogLayout>(catalog_json) else {
        return Vec::new();
    };
    catalog
        .assets
        .into_iter()
        .map(|asset| LibraryAsset {
            id: asset.id,
            name: if asset.name.is_empty() {
                "Audio".to_owned()
            } else {
                asset.name
            },
            path: asset.path,
            sample_rate: asset.sample_rate,
            size_bytes: asset.size,
        })
        .collect()
}

/// One MIDI note with its full authoring contract, so piano-roll edits
/// can commit a lossless `replace_midi_note_contracts` (lyric,
/// articulation, vibrato and curve metadata survive an edit, exactly as
/// the roll preserves them through its model).
#[derive(Debug, Clone, PartialEq)]
pub struct PianoNote {
    pub track_id: u32,
    pub region_id: u32,
    pub pitch: u8,
    pub midi_channel: u8,
    pub articulation: u8,
    pub velocity: u8,
    pub start_beat: f32,
    pub length_beats: f32,
    pub lyric: String,
    pub phoneme: String,
    pub pitch_curve_cents: Vec<i16>,
    pub vibrato_depth_cents: u16,
    pub vibrato_rate_millihz: u16,
    pub portamento_samples: u32,
    pub probability: u8,
    pub repeat_count: u16,
    /// Comp-lane take tag mirrored from the contract (batch 420);
    /// 0 = untagged. Carried through notes_to_contracts so UI edits
    /// do not silently strip lane tags.
    pub take_id: u32,
    /// Notation voice mirrored from the contract (batch 453):
    /// 0 = voice 1 (single-voice default); 1..=3 = voices 2..=4.
    /// Carried through notes_to_contracts like take_id.
    pub voice: u8,
    /// Grace (ornament) flag mirrored from the contract (batch
    /// 456): paints as a small slashed head in notation.
    /// Carried through notes_to_contracts like take_id.
    pub grace: bool,
    /// Per-note stem-direction override mirrored from the
    /// contract (batch 479): `None` = follow the rules.
    /// Carried through notes_to_contracts like take_id.
    pub stem_up: Option<bool>,
    /// Fermata (hold) mark mirrored from the contract (batch 495).
    /// Carried through notes_to_contracts like take_id.
    pub fermata: bool,
    /// Volta ending role mirrored from the contract (batch 566):
    /// 0 = none, 1 = first ending, 2 = second ending.
    pub volta: u8,
    /// Slur phrase start/end mirrored from the contract (batch 496).
    /// Carried through notes_to_contracts like take_id.
    pub slur_start: bool,
    pub slur_end: bool,
    /// Hairpin span role mirrored from the contract (batch 498):
    /// 0 = none, 1/2 = crescendo start/end, 3/4 = decrescendo
    /// start/end. Carried through notes_to_contracts like take_id.
    pub hairpin: u8,
    /// Breath mark mirrored from the contract (batch 499).
    /// Carried through notes_to_contracts like take_id.
    pub breath: bool,
    /// Ottava span role mirrored from the contract (batch 502):
    /// 0 = none, 1/2 = 8va start/end, 3/4 = 8vb start/end.
    /// Carried through notes_to_contracts like take_id.
    pub ottava: u8,
    /// Ornament mark mirrored from the contract (batch 511):
    /// 0 none, 1 trill, 2 turn, 3 inverted turn, 4 mordent,
    /// 5 inverted mordent. Carried through notes_to_contracts
    /// like take_id.
    pub ornament: u8,
    /// Arpeggio mark mirrored from the contract (batch 514).
    /// Carried through notes_to_contracts like take_id.
    pub arpeggio: bool,
    /// Tremolo slash count mirrored from the contract
    /// (batch 516): 0 none, 1..=3 slashes. Carried through
    /// notes_to_contracts like take_id.
    pub tremolo: u8,
    /// Glissando span start/end mirrored from the contract
    /// (batch 517). Carried through notes_to_contracts like
    /// take_id.
    pub gliss_start: bool,
    pub gliss_end: bool,
    /// Cue-note mark mirrored from the contract (batch 518):
    /// smaller painted head. Carried through notes_to_contracts
    /// like take_id.
    pub cue: bool,
    /// Harmonic-notehead mark mirrored from the contract
    /// (batch 519): diamond head. Carried through
    /// notes_to_contracts like take_id.
    pub harmonic: bool,
    /// Fingering digit mirrored from the contract (batch 522):
    /// 0 none, 1..=5 the suggested finger. Carried through
    /// notes_to_contracts like take_id.
    pub fingering: u8,
    /// Laissez-vibrer mark mirrored from the contract
    /// (batch 526). Carried through notes_to_contracts like
    /// take_id.
    pub let_ring: bool,
    /// Slash-notehead mark mirrored from the contract
    /// (batch 531). Carried through notes_to_contracts like
    /// take_id.
    pub slash_head: bool,
    /// String number mirrored from the contract (batch 532):
    /// 0 none, 1..=6 circled digit. Carried through
    /// notes_to_contracts like take_id.
    pub string_number: u8,
    /// Parenthesized mark mirrored from the contract
    /// (batch 533). Carried through notes_to_contracts like
    /// take_id.
    pub parenthesized: bool,
    /// Per-note expression curves mirrored from the contract (Note
    /// Expression / MPE): each entry pairs a parameter with its points,
    /// ordered by offset from the note start with normalized -1..=1 values.
    /// Carried through notes_to_contracts so UI note edits keep them.
    pub note_expression: Vec<(NoteExpressionParameter, Vec<NoteExpressionPoint>)>,
}

/// Formats a MIDI pitch without underflowing at note 0 (`C-1`). Values above
/// the MIDI range are clamped so malformed authoring data stays printable.
pub fn midi_pitch_label(pitch: u8) -> String {
    const PITCH_NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let pitch = pitch.min(127);
    format!(
        "{}{}",
        PITCH_NAMES[(pitch % 12) as usize],
        i16::from(pitch) / 12 - 1
    )
}

/// Parses the engine's canonical `midi_notes_json` into notes, sanitized
/// like the piano roll (`sanitize_notes`): pitches and velocities
/// clamped, lengths floored, sorted by track/start/pitch. Malformed
/// input yields no notes.
pub fn parse_midi_notes(notes_json: &str, samples_to_beats: impl Fn(u64) -> f64) -> Vec<PianoNote> {
    parse_midi_notes_with_onsets(notes_json, samples_to_beats)
        .into_iter()
        .map(|(note, _)| note)
        .collect()
}

pub(crate) fn parse_midi_notes_with_onsets(
    notes_json: &str,
    samples_to_beats: impl Fn(u64) -> f64,
) -> Vec<(PianoNote, u64)> {
    try_parse_midi_notes_with_onsets(notes_json, samples_to_beats).unwrap_or_default()
}

pub(crate) fn try_parse_midi_notes_with_onsets(
    notes_json: &str,
    samples_to_beats: impl Fn(u64) -> f64,
) -> Option<Vec<(PianoNote, u64)>> {
    fn default_vibrato_rate() -> u16 {
        5_000
    }
    fn default_probability() -> u8 {
        100
    }
    fn default_repeat_count() -> u16 {
        1
    }
    #[derive(Deserialize)]
    struct NoteLayout {
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
        #[serde(default)]
        region_id: u32,
        #[serde(default)]
        midi_channel: u8,
        #[serde(default)]
        articulation: u8,
        #[serde(default)]
        lyric: String,
        #[serde(default)]
        phoneme: String,
        #[serde(default)]
        pitch_curve_cents: Vec<i16>,
        #[serde(default)]
        vibrato_depth_cents: u16,
        #[serde(default = "default_vibrato_rate")]
        vibrato_rate_millihz: u16,
        #[serde(default)]
        portamento_samples: u32,
        #[serde(default = "default_probability")]
        probability: u8,
        #[serde(default = "default_repeat_count")]
        repeat_count: u16,
        #[serde(default)]
        take_id: u32,
        #[serde(default)]
        voice: u8,
        #[serde(default)]
        grace: bool,
        #[serde(default)]
        stem_up: Option<bool>,
        #[serde(default)]
        fermata: bool,
        #[serde(default)]
        volta: u8,
        #[serde(default)]
        slur_start: bool,
        #[serde(default)]
        slur_end: bool,
        #[serde(default)]
        hairpin: u8,
        #[serde(default)]
        breath: bool,
        #[serde(default)]
        ottava: u8,
        #[serde(default)]
        ornament: u8,
        #[serde(default)]
        arpeggio: bool,
        #[serde(default)]
        tremolo: u8,
        #[serde(default)]
        gliss_start: bool,
        #[serde(default)]
        gliss_end: bool,
        #[serde(default)]
        cue: bool,
        #[serde(default)]
        harmonic: bool,
        #[serde(default)]
        fingering: u8,
        #[serde(default)]
        let_ring: bool,
        #[serde(default)]
        slash_head: bool,
        #[serde(default)]
        string_number: u8,
        #[serde(default)]
        parenthesized: bool,
        #[serde(default)]
        note_expression: Vec<(NoteExpressionParameter, Vec<NoteExpressionPoint>)>,
    }
    let layouts = serde_json::from_str::<Vec<NoteLayout>>(notes_json).ok()?;
    let mut notes = layouts
        .into_iter()
        .filter_map(|layout| {
            let start_beat = samples_to_beats(layout.start_sample);
            let end_beat =
                samples_to_beats(layout.start_sample.saturating_add(layout.length_samples));
            if !start_beat.is_finite() || !end_beat.is_finite() {
                return None;
            }
            Some((
                PianoNote {
                    track_id: layout.track_id,
                    region_id: layout.region_id,
                    pitch: layout.pitch.min(127),
                    midi_channel: layout.midi_channel.min(15),
                    articulation: layout.articulation.min(127),
                    velocity: layout.velocity.clamp(1, 127),
                    start_beat: start_beat.max(0.0) as f32,
                    length_beats: ((end_beat - start_beat).max(0.015625)) as f32,
                    lyric: layout.lyric,
                    phoneme: layout.phoneme,
                    pitch_curve_cents: layout.pitch_curve_cents,
                    vibrato_depth_cents: layout.vibrato_depth_cents,
                    vibrato_rate_millihz: layout.vibrato_rate_millihz.clamp(500, 20_000),
                    portamento_samples: layout.portamento_samples,
                    probability: layout.probability.min(100),
                    repeat_count: layout.repeat_count.max(1),
                    take_id: layout.take_id,
                    voice: layout.voice.min(3),
                    grace: layout.grace,
                    stem_up: layout.stem_up,
                    fermata: layout.fermata,
                    volta: layout.volta,
                    slur_start: layout.slur_start,
                    slur_end: layout.slur_end,
                    hairpin: layout.hairpin,
                    breath: layout.breath,
                    ottava: layout.ottava,
                    ornament: layout.ornament,
                    arpeggio: layout.arpeggio,
                    tremolo: layout.tremolo,
                    gliss_start: layout.gliss_start,
                    gliss_end: layout.gliss_end,
                    cue: layout.cue,
                    harmonic: layout.harmonic,
                    fingering: layout.fingering,
                    let_ring: layout.let_ring,
                    slash_head: layout.slash_head,
                    string_number: layout.string_number,
                    parenthesized: layout.parenthesized,
                    note_expression: layout.note_expression,
                },
                layout.start_sample,
            ))
        })
        .collect::<Vec<_>>();
    notes.sort_by(|a, b| {
        a.0.track_id
            .cmp(&b.0.track_id)
            .then_with(|| a.0.start_beat.total_cmp(&b.0.start_beat))
            .then_with(|| a.0.pitch.cmp(&b.0.pitch))
    });
    Some(notes)
}

/// Index (into `notes`) of the note under a canvas point, if any.
pub fn note_at(notes: &[PianoNote], geometry: &PianoRollGeometry, x: f32, y: f32) -> Option<usize> {
    let pitch = geometry.pitch_at_y(y);
    let beat = geometry.beat_at_x(x);
    notes.iter().position(|note| {
        note.pitch == pitch && beat >= note.start_beat && beat < note.start_beat + note.length_beats
    })
}

/// Left edge (in beats) of the window the piano-roll paint resolved
/// for the current frame (see `set_piano_roll_window_start`). The
/// window offset lives beside the geometry — not in a struct field —
/// so the paint (`draw_piano`) and the pointer handler, which share
/// this geometry through the app's stashed `piano_geometry`, cannot
/// drift apart, and existing geometry literals keep their historical
/// zero-offset meaning. The default 0.0 is the fit-to-width mapping
/// every pre-window caller relies on; `piano_roll_geometry` resets it
/// to 0.0 on construction and the paint sets the resolved start
/// immediately after constructing its geometry each frame.
thread_local! {
    static PIANO_ROLL_WINDOW_START: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}

/// The piano-roll window start currently in effect (0.0 = fit-to-width
/// from beat 0, the historical mapping).
pub fn piano_roll_window_start() -> f32 {
    PIANO_ROLL_WINDOW_START.with(|cell| cell.get())
}

/// Set the piano-roll window start for the geometry mappings below.
/// Non-finite or negative starts sanitize to 0.0 (fit-to-width), so a
/// stale scroll value can never poison the canvas origin.
pub fn set_piano_roll_window_start(start: f32) {
    let start = if start.is_finite() && start > 0.0 {
        start
    } else {
        0.0
    };
    PIANO_ROLL_WINDOW_START.with(|cell| cell.set(start));
}

/// Pixel layout of one piano-roll canvas, fit-to-width like the arrange
/// canvas. The pitch window fits the visible notes (expanded by two
/// semitones, clamped to 0..127); an empty roll shows a default octave.
/// The beat window the paint shows is the span the caller fitted
/// (`timeline_end_beats` argument of [`piano_roll_geometry`]) shifted
/// by the window start from [`set_piano_roll_window_start`] (0.0 when
/// fitting the whole timeline, as before windowed follow existed).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PianoRollGeometry {
    pub px_per_beat: f32,
    pub px_per_pitch: f32,
    pub top_pitch: u8,
    pub bottom_pitch: u8,
}

impl PianoRollGeometry {
    pub fn x_for_beat(&self, beat: f32) -> f32 {
        (beat.max(0.0) - piano_roll_window_start()) * self.px_per_beat
    }

    pub fn y_for_pitch(&self, pitch: u8) -> f32 {
        (self.top_pitch.saturating_sub(pitch) as f32) * self.px_per_pitch
    }

    /// Beat at a canvas x (inverse of [`Self::x_for_beat`]).
    pub fn beat_at_x(&self, x: f32) -> f32 {
        if self.px_per_beat > 0.0 && x.is_finite() {
            (x / self.px_per_beat + piano_roll_window_start()).max(0.0)
        } else {
            0.0
        }
    }

    /// Pitch at a canvas y (inverse of [`Self::y_for_pitch`]), clamped to
    /// the visible window.
    pub fn pitch_at_y(&self, y: f32) -> u8 {
        if self.px_per_pitch <= 0.0 || !y.is_finite() {
            return self.top_pitch;
        }
        let row = (y / self.px_per_pitch).floor() as i32;
        (i32::from(self.top_pitch) - row)
            .clamp(i32::from(self.bottom_pitch), i32::from(self.top_pitch)) as u8
    }
}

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
#[path = "arrange_model_tests.rs"]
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
