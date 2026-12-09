//! Persisted seams for the next generation of the project model.
//!
//! These types deliberately describe control-plane state only.  They do not
//! instantiate plugins or perform audio work, which keeps project hydration,
//! undo, offline rendering, and real-time processing independently evolvable.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const PROJECT_CONTRACT_VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum PluginFormat {
    Clap,
    Vst3,
    AudioUnit,
    BuiltIn,
}

/// One declarative unit inside a built-in device. This is the branch of the
/// project document an AI editor may touch; everything else in the document
/// (opaque third-party plugins especially) is off limits by contract.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BuiltinUnit {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub parameters: std::collections::BTreeMap<String, f64>,
}

/// One edge between two unit ports. Ports are named `"{unit_id}:{port}"` in
/// the unit's namespace; the edge references exactly one outgoing port.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BuiltinLink {
    pub from: String,
    pub to: String,
}

/// The declarative graph of a built-in device. External plug-ins never carry
/// this branch; their state stays an opaque, checksummed base64 blob.
/// `deny_unknown_fields` makes the AI edit boundary strict: unknown keys in
/// this branch fail at load instead of being silently dropped.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BuiltinDataflow {
    pub units: Vec<BuiltinUnit>,
    pub links: Vec<BuiltinLink>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PluginInstanceContract {
    pub instance_id: String,
    #[serde(default)]
    pub track_id: u32,
    #[serde(default)]
    pub slot_index: u32,
    pub format: PluginFormat,
    pub bundle_path: String,
    pub plugin_id: String,
    #[serde(default)]
    pub bus_layout: Vec<String>,
    /// Component identifiers for multi-component formats.
    #[serde(default)]
    pub component_ids: Vec<String>,
    #[serde(default)]
    pub input_channels: u16,
    #[serde(default)]
    pub output_channels: u16,
    #[serde(default)]
    pub sidechain_channels: u16,
    #[serde(default)]
    pub parameter_ids: Vec<String>,
    #[serde(default)]
    pub parameter_values: Vec<f32>,
    #[serde(default)]
    pub latency_samples: u32,
    #[serde(default)]
    pub state_blob: Vec<u8>,
    #[serde(default)]
    pub gui_state: Vec<u8>,
    #[serde(default)]
    pub bypassed: bool,
    #[serde(default)]
    pub offline: bool,
    #[serde(default)]
    pub quarantined: bool,
    /// Fingerprint captured at admission time.  Empty is allowed for legacy
    /// projects and means the instance must be re-admitted before trusting a
    /// cached state blob.
    #[serde(default)]
    pub binary_hash: String,
    #[serde(default)]
    pub capability: String,
    #[serde(default)]
    pub plugin_version: String,
    #[serde(default)]
    pub architecture: String,
    #[serde(default)]
    pub state_schema_version: u32,
    #[serde(default)]
    pub state_generation: u64,
    /// Declarative units and links for built-in devices. Absent for
    /// third-party plug-ins; external plug-in state is opaque and untouched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<BuiltinDataflow>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MidiLearnMappingContract {
    pub mapping_id: String,
    pub device_id: String,
    pub channel: u8,
    pub controller: u16,
    pub target_instance_id: String,
    pub target_parameter_id: String,
    #[serde(default = "zero")]
    pub min: f32,
    #[serde(default = "one")]
    pub max: f32,
    #[serde(default)]
    pub curve: f32,
    #[serde(default)]
    pub pickup: bool,
    #[serde(default)]
    pub macro_group: Option<String>,
}

/// A scheduled note is part of the project document, not transient engine
/// state. Keeping the primitive representation here lets every host surface
/// (GUI, CLI, history and reload) use the same validation rules.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MidiNoteContract {
    pub track_id: u32,
    /// Owning arrangement region. Zero keeps compatibility with legacy
    /// track-scoped MIDI notes that predate region ownership.
    #[serde(default)]
    pub region_id: u32,
    pub pitch: u8,
    /// Original MIDI channel (zero-based). The audio scheduler currently
    /// plays notes through their owning track, while MIDI import/export keeps
    /// this source channel for lossless file round trips.
    #[serde(default)]
    pub midi_channel: u8,
    /// Expression-map articulation identity carried into the realtime MIDI
    /// stream. Zero is the instrument's default articulation.
    #[serde(default)]
    pub articulation: u8,
    pub velocity: u8,
    pub start_sample: u64,
    pub length_samples: u64,
    /// Optional vocal lyric preserved by OpenUtau import. Ordinary MIDI
    /// notes keep this empty while sharing the same canonical timeline model.
    #[serde(default)]
    pub lyric: String,
    /// Optional per-note vocal articulation shared by OpenUtau and native
    /// vocal editors. Pitch offsets are stored in cents at normalized points.
    #[serde(default)]
    pub phoneme: String,
    #[serde(default)]
    pub pitch_curve_cents: Vec<i16>,
    #[serde(default)]
    pub vibrato_depth_cents: u16,
    /// Per-note vibrato rate in millihertz. Kept in the project contract so
    /// the piano-roll value survives native project save/reload without a UI
    /// sidecar being treated as authoritative.
    #[serde(default = "default_midi_vibrato_rate_millihz")]
    pub vibrato_rate_millihz: u16,
    #[serde(default)]
    pub portamento_samples: u32,
    #[serde(default = "default_note_probability")]
    pub probability: u8,
    #[serde(default = "default_note_repeat_count")]
    pub repeat_count: u16,
}

/// MIDI messages emitted for an articulation at note-on or note-off.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExpressionMapOutput {
    KeySwitch {
        note: u8,
        velocity: u8,
        /// Zero means a latched switch (legacy behavior); positive values are
        /// released after this many 960-PPQN ticks.
        #[serde(default)]
        length_ticks: u32,
    },
    ProgramChange {
        bank_msb: Option<u8>,
        bank_lsb: Option<u8>,
        program: u8,
    },
    ControlChange {
        controller: u8,
        value: u8,
    },
    ChannelPressure {
        value: u8,
    },
    PitchBend {
        value: i16,
    },
}

impl ExpressionMapOutput {
    pub fn validate(&self) -> bool {
        match self {
            Self::KeySwitch {
                note,
                velocity,
                length_ticks,
            } => *note < 128 && (1..=127).contains(velocity) && *length_ticks <= 96_000,
            Self::ProgramChange {
                bank_msb,
                bank_lsb,
                program,
            } => {
                bank_msb.is_none_or(|value| value < 128)
                    && bank_lsb.is_none_or(|value| value < 128)
                    && *program < 128
            }
            Self::ControlChange { controller, value } => *controller < 128 && *value < 128,
            Self::ChannelPressure { value } => *value < 128,
            Self::PitchBend { value } => (-8192..=8191).contains(value),
        }
    }
}

/// A track-local MIDI articulation mapping. Messages are emitted on its
/// configured zero-based channel when notes carrying this ID start or end.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExpressionMapEntry {
    pub articulation_id: u8,
    #[serde(default)]
    pub name: String,
    /// Read only when migrating early projects written by the first keyswitch editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyswitch_pitch: Option<u8>,
    #[serde(default)]
    pub channel: u8,
    /// Exclusive ExpressionMapPro direction group (0 keeps legacy ART-ID behavior).
    #[serde(default)]
    pub group: u8,
    #[serde(default)]
    pub outputs: Vec<ExpressionMapOutput>,
    /// MIDI messages sent when a note carrying this articulation ends.
    #[serde(default)]
    pub off_outputs: Vec<ExpressionMapOutput>,
    /// Messages sent when the active exclusive-group articulation changes.
    #[serde(default)]
    pub transition_off_outputs: Vec<ExpressionMapOutput>,
}

fn default_note_probability() -> u8 {
    100
}
fn default_note_repeat_count() -> u16 {
    1
}
fn default_midi_vibrato_rate_millihz() -> u16 {
    5_000
}

/// Persisted logical sidechain edge. Runtime audio buffers are intentionally
/// not serialized; hydration recreates the owned buffer publication from the
/// source and destination track identities.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SidechainRouteContract {
    pub source_id: u32,
    pub destination_id: u32,
    pub plugin_index: u32,
    #[serde(default = "default_sidechain_tap_point")]
    pub tap_point: u32,
}

fn default_sidechain_tap_point() -> u32 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FeedbackRouteContract {
    pub source_id: u32,
    pub destination_id: u32,
    pub gain: f32,
}

/// An acyclic audio edge. Primary routes feed the track's output chain; sends
/// add a parallel tap to a bus. Both carry stable IDs and gain through JSON,
/// history, project hydration, and the compiled processing order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AudioRouteContract {
    pub source_id: u32,
    pub destination_id: u32,
    pub gain: f32,
    /// Parallel auxiliary send rather than the track's primary output route.
    #[serde(default)]
    pub send: bool,
    /// Selects the source tap before its fader; only meaningful for sends.
    #[serde(default)]
    pub pre_fader: bool,
}

impl MidiNoteContract {
    pub fn validate(&self) -> Result<()> {
        if self.pitch > 127
            || self.midi_channel >= 16
            || self.velocity == 0
            || self.velocity > 127
            || self.length_samples == 0
        {
            bail!("invalid MIDI note fields");
        }
        if self.start_sample.checked_add(self.length_samples).is_none() {
            bail!("MIDI note range overflows sample position");
        }
        if self.phoneme.len() > 128 || self.phoneme.contains('\0') {
            bail!("MIDI note phoneme is invalid");
        }
        if self.lyric.len() > 1_024 || self.lyric.contains('\0') {
            bail!("MIDI note lyric is invalid");
        }
        if self.pitch_curve_cents.len() > 256 {
            bail!("MIDI note pitch curve is too large");
        }
        if !(500..=20_000).contains(&self.vibrato_rate_millihz) {
            bail!("MIDI note vibrato rate is outside the supported range");
        }
        if u64::from(self.portamento_samples) > self.length_samples {
            bail!("MIDI note portamento exceeds note length");
        }
        if self.probability > 100 || self.repeat_count == 0 {
            bail!("MIDI note probability/repeat attributes are invalid");
        }
        Ok(())
    }
}

/// One control point of a caller-supplied ease curve in the unit square.
/// `t` runs 0 (segment start) to 1 (segment end); `y` is the eased amount.
/// `x` values inside the unit interval keep the cubic Bézier invertible on
/// `x`, which is what the evaluator needs to map normalized time to value.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// The interpolation shapes an authored curve can carry. Serializes tagged
/// with `kind`; the legacy sigmoid lives in [`Curve::Shortcut`] and keeps the
/// original bare-number encoding.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Shape {
    /// A straight line from left to right value.
    Linear,
    /// Holds the left value; jumps to the right value at `amount == 1`.
    Step,
    /// Cubic Bézier ease between the segment endpoints with the two given
    /// control points (endpoints are implicitly (0, 0) and (1, 1)).
    Bezier { p: [Point; 2] },
}

/// The interpolation of one automation curve segment. Legacy projects store
/// a bare `curve` number; new shapes serialize as `{"kind": "..."}` objects,
/// so older projects round-trip byte-identically and each entity carries a
/// single, unambiguous representation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Curve {
    /// Legacy sigmoid weight in `-1.0..=1.0`; `0.0` is a straight line.
    Shortcut(f32),
    /// Explicit shapes added by the curve unification.
    Shaped(Shape),
}

impl Default for Curve {
    fn default() -> Self {
        Self::Shortcut(0.0)
    }
}

impl Curve {
    /// True when the shape is finite and within its valid parameter range.
    pub fn is_valid(self) -> bool {
        match self {
            Curve::Shortcut(weight) => weight.is_finite() && (-1.0..=1.0).contains(&weight),
            Curve::Shaped(Shape::Linear) | Curve::Shaped(Shape::Step) => true,
            Curve::Shaped(Shape::Bezier { p }) => {
                let [first, second] = p;
                [first, second].into_iter().all(|point| {
                    point.x.is_finite()
                        && point.y.is_finite()
                        && (0.0..=1.0).contains(&point.x)
                        && (0.0..=1.0).contains(&point.y)
                }) && first.x <= second.x
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AutomationPointContract {
    pub time: f64,
    pub value: f32,
    #[serde(default)]
    pub curve: Curve,
}

/// Canonicalizes a contract lane to the exact form the native lane
/// stores after load (see `pack_lane_triples`): Shortcut segments
/// pass through, Linear becomes shortcut weight 0, and Step/Bezier
/// segments bake to linear sub-points. Applying this when a
/// document is loaded (and when built from the engine layout) makes
/// save -> load -> save byte-stable for shaped lanes: the first
/// save after a load already carries the baked form the engine
/// will snapshot back.
pub fn canonicalize_automation_lane(points: &mut Vec<AutomationPointContract>) {
    if points.is_empty() {
        return;
    }
    let triples: Vec<(f64, f64, Curve)> = points
        .iter()
        .map(|point| (point.time, f64::from(point.value), point.curve.clone()))
        .collect();
    let packed = crate::automation::curve_eval::pack_lane_triples(&triples);
    *points = packed
        .chunks_exact(3)
        .map(|chunk| AutomationPointContract {
            time: chunk[0],
            value: chunk[1] as f32,
            curve: Curve::Shortcut(chunk[2] as f32),
        })
        .collect();
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TempoEventContract {
    pub beat: f64,
    pub bpm: f64,
    #[serde(default)]
    pub ramp: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimeSignatureEventContract {
    pub beat: f64,
    pub numerator: u8,
    pub denominator: u8,
}

impl TimeSignatureEventContract {
    pub fn validate(&self) -> Result<()> {
        if !self.beat.is_finite()
            || self.beat < 0.0
            || !(1..=32).contains(&self.numerator)
            || !matches!(self.denominator, 1 | 2 | 4 | 8 | 16 | 32)
        {
            bail!("invalid time signature event");
        }
        Ok(())
    }
}

impl TempoEventContract {
    pub fn validate(&self) -> Result<()> {
        if !self.beat.is_finite()
            || self.beat < 0.0
            || !self.bpm.is_finite()
            || !(20.0..=300.0).contains(&self.bpm)
        {
            bail!("invalid tempo event");
        }
        Ok(())
    }
}

impl AutomationPointContract {
    pub fn validate(&self) -> Result<()> {
        if !self.time.is_finite()
            || self.time < 0.0
            || self.time.fract() != 0.0
            || !self.value.is_finite()
            || !self.curve.is_valid()
        {
            bail!("invalid automation point");
        }
        Ok(())
    }
}

/// A persisted macro fan-out edge.  Macro values stay normalized (0..=1),
/// while the edge carries the target parameter range and curve so the same
/// mapping can be reconstructed after reload on any plugin format.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MacroMappingContract {
    pub mapping_id: String,
    pub macro_index: u8,
    pub target_instance_id: String,
    pub target_parameter_id: String,
    #[serde(default = "zero")]
    pub min: f32,
    #[serde(default = "one")]
    pub max: f32,
    #[serde(default)]
    pub curve: f32,
    #[serde(default)]
    pub invert: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WarpMarkerContract {
    pub marker_id: String,
    pub region_id: u32,
    pub source_sample: u64,
    pub timeline_sample: u64,
    #[serde(default = "default_algorithm")]
    pub algorithm: String,
    #[serde(default)]
    pub pitch_semitones: f32,
    #[serde(default)]
    pub transient: bool,
    #[serde(default)]
    pub analysis_generation: u64,
    #[serde(default)]
    pub cache_generation: u64,
}

/// One transient hitpoint inside a region's source window, in
/// source-file samples (at the source file's native rate). Detected
/// hitpoints are analysis results the user can slice at; manual ones
/// were placed by hand. `strength` is the detector's energy-jump ratio
/// for detected points and a free-form marker for manual ones.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HitpointContract {
    pub region_id: u32,
    pub source_sample: u64,
    #[serde(default)]
    pub strength: f32,
    #[serde(default)]
    pub manual: bool,
}

/// Which continuous MIDI controller lane a clip controller event
/// belongs to. Tagged `kind` with snake_case variants, following the
/// [`ExpressionMapOutput`] precedent in this file. The derived `Ord`
/// (pitch bend before CCs, CCs by number) is the canonical lane order
/// documents are validated and sorted in.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClipControllerKind {
    PitchBend,
    Cc { number: u8 },
}

/// One continuous-controller event (pitch bend or a CC point) on a
/// track. `region_id == 0` keeps the lane track-scoped on the timeline,
/// like legacy track-scoped notes; a non-zero `region_id` binds the
/// event to that clip on the same track. `sample` is an absolute
/// timeline sample. `value` is signed pitch bend in `-8192..=8191` for
/// [`ClipControllerKind::PitchBend`] and a 7-bit `0..=127` value for
/// [`ClipControllerKind::Cc`]; validation is fail-closed per kind.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClipControllerEventContract {
    pub track_id: u32,
    #[serde(default)]
    pub region_id: u32,
    pub kind: ClipControllerKind,
    pub sample: u64,
    pub value: i32,
}

impl ClipControllerEventContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 {
            bail!("clip controller event references track 0");
        }
        match self.kind {
            ClipControllerKind::PitchBend => {
                if !(-8192..=8191).contains(&self.value) {
                    bail!("pitch-bend value {} is outside -8192..=8191", self.value);
                }
            }
            ClipControllerKind::Cc { number } => {
                if number > 127 {
                    bail!("controller number {number} is outside 0..=127");
                }
                if !(0..=127).contains(&self.value) {
                    bail!(
                        "controller {} value {} is outside 0..=127",
                        number,
                        self.value
                    );
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum RenderTargetKind {
    Track,
    Bus,
    Master,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RenderTargetContract {
    pub target_id: String,
    pub kind: RenderTargetKind,
    pub source_id: u32,
    #[serde(default)]
    pub pre_fader: bool,
    #[serde(default)]
    pub include_inserts: bool,
    #[serde(default)]
    pub include_tail: bool,
    #[serde(default)]
    pub offline_generation: u64,
}

/// Persisted identity for a track freeze render. The file itself is an asset
/// and may be missing on another machine; the metadata lets the loader mark it
/// stale instead of silently using an unrelated replacement.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FreezeArtifactContract {
    pub track_id: u32,
    pub project_generation: u64,
    pub audio_generation: u64,
    pub total_samples: u64,
    pub sample_rate: u32,
    pub path: String,
    pub content_checksum: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenUtauVocalContract {
    pub source_path: String,
    pub rendered_audio_path: String,
    #[serde(default)]
    pub singer: String,
    #[serde(default)]
    pub source_generation: u64,
    /// Content identities make a source/render pair auditable after the
    /// project is moved, re-rendered, or edited by an external vocal tool.
    #[serde(default)]
    pub source_hash: String,
    #[serde(default)]
    pub rendered_audio_hash: String,
    #[serde(default)]
    pub rendered_audio_bytes: u64,
    #[serde(default)]
    pub rendered_sample_rate: Option<u32>,
    #[serde(default)]
    pub rendered_channels: Option<u16>,
    #[serde(default)]
    pub rendered_frames: Option<u64>,
    #[serde(default)]
    pub source_note_count: u64,
    #[serde(default)]
    pub source_singers: Vec<String>,
    /// Normalized Hirari tuning controls used to produce the rendered score.
    /// Keeping them beside the source/render hashes makes a vocal take
    /// reproducible after reload instead of treating tuning as UI-only state.
    #[serde(default = "default_tuning")]
    pub tuning: OpenUtauTuningContract,
}

/// Unscaled member-fader value for a Track Stack. Persisting this explicitly
/// avoids trying to recover it from a muted or clamped post-stack fader.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackStackBaseVolumeContract {
    pub track_id: u32,
    pub base_volume: f32,
}

/// Persisted Track Stack topology.  The stack is a control-plane grouping;
/// DSP routing remains owned by the native engine after hydration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackStackContract {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub member_track_ids: Vec<u32>,
    #[serde(default = "one")]
    pub master_gain: f32,
    #[serde(default)]
    pub collapsed: bool,
}

/// Persisted VCA control topology. Unlike an audio bus, a VCA multiplies
/// member track faders without creating an audio summing node.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VcaGroupContract {
    pub id: u32,
    #[serde(default = "one")]
    pub gain: f32,
    #[serde(default)]
    pub track_ids: Vec<u32>,
}

impl VcaGroupContract {
    pub fn validate(&self) -> Result<()> {
        // `windows(2)` only catches adjacent repeats. Hydration assigns the
        // members through a set, so `[7, 8, 7]` would silently collapse to two
        // members after a save that accepted it.
        let mut members = HashSet::with_capacity(self.track_ids.len());
        if self.id == 0
            || !self.gain.is_finite()
            || !(0.0..=8.0).contains(&self.gain)
            || self.track_ids.contains(&0)
            || !self
                .track_ids
                .iter()
                .all(|track_id| members.insert(*track_id))
        {
            bail!("invalid VCA group");
        }
        Ok(())
    }
}

/// One track's chord-track-follow opt-in. This is the control-plane
/// mirror element for [`crate::project::ProjectTrack::follow_chord_track`]:
/// the document carries the flag on the track itself (skip-if-false, so
/// legacy files are byte-identical), while the running core keeps the
/// follower set in one sorted table that save overlays onto the
/// document tracks and load restores through
/// `restore_chord_follow_tracks_json`, mirroring the groove/marker
/// snapshot precedent. Follow is apply-on-demand only (see
/// `apply_chord_follow_to_track`); it never harmonizes live playback.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackChordFollowContract {
    pub track_id: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub follow_chord_track: bool,
}

impl TrackChordFollowContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 {
            bail!("invalid chord-follow track id");
        }
        Ok(())
    }
}

/// Largest packed track color: `0x00RRGGBB`. The top byte is reserved
/// (alpha / future flags), so a color above this bound is not representable
/// and every admission path (live setter, mirror restore, document
/// validation) refuses it instead of silently masking it.
pub const MAX_TRACK_COLOR: u32 = 0x00FF_FFFF;

/// One track's visual attributes: an optional packed `0x00RRGGBB` color
/// and a hide flag. This is the control-plane mirror element for
/// [`crate::project::ProjectTrack::color`] / `hidden`, mirroring
/// [`TrackChordFollowContract`]: the document carries the attributes on
/// the track itself (skip-if-none/false, so legacy files are
/// byte-identical), while the running core keeps them in one sorted
/// table that save overlays onto the document tracks and load restores
/// with native-id remapping. No row means the defaults (`color: None`,
/// `hidden: false`); the UI's palette-by-index fallback is unchanged.
/// Hide is purely a document/mirror attribute in this wave — arrange
/// filtering is a later UI wave, and the native engine is untouched.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackVisualContract {
    pub track_id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
}

impl TrackVisualContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 || self.color.is_some_and(|color| color > MAX_TRACK_COLOR) {
            bail!("invalid track visual");
        }
        Ok(())
    }
}

/// Input-monitor mode codes persisted on each document track. Auto (0)
/// is the default every fresh track starts in, so the document field
/// skips serialization at zero and legacy documents stay byte-identical;
/// the engine stores the same codes in its per-track realtime runtime
/// (`crate::track_runtime::INPUT_MONITOR_*`).
pub const INPUT_MONITOR_MODE_AUTO: u8 = 0;
pub const INPUT_MONITOR_MODE_IN: u8 = 1;
pub const INPUT_MONITOR_MODE_OFF: u8 = 2;

/// One track's input-monitor mode. This is the control-plane mirror
/// element for [`crate::project::ProjectTrack::input_monitor_mode`],
/// mirroring [`TrackVisualContract`]: the document carries the mode on
/// the track itself (skip-if-Auto), while the running core keeps the
/// non-default modes in one sorted table that save overlays onto the
/// document tracks and load restores with native-id remapping before
/// pushing each mode back into the engine runtime. No row means Auto.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackInputMonitorContract {
    pub track_id: u32,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub input_monitor_mode: u8,
}

impl TrackInputMonitorContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 || self.input_monitor_mode > INPUT_MONITOR_MODE_OFF {
            bail!("invalid track input monitor mode");
        }
        Ok(())
    }
}

/// One track's deactivation flag. This is the control-plane mirror
/// element for [`crate::project::ProjectTrack::deactivated`],
/// mirroring [`TrackInputMonitorContract`]: the document carries the
/// flag on the track itself (skip-if-false), while the running core
/// keeps the deactivated tracks in one sorted table that save overlays
/// onto the document tracks and load restores with native-id remapping
/// before pushing each flag back into the engine runtime, whose gate
/// silences the track (no audio, no DSP/plugins, frozen playback
/// included) without touching its data. No row means active. The flag
/// is a plain bool, so every value is representable and no range bound
/// is needed beyond the track id.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackDeactivatedContract {
    pub track_id: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub deactivated: bool,
}

impl TrackDeactivatedContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 {
            bail!("invalid track deactivation");
        }
        Ok(())
    }
}

pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

pub(crate) fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MarkerContract {
    pub id: u32,
    pub label: String,
    pub beat: f64,
    #[serde(default)]
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_beat: Option<f64>,
}

impl MarkerContract {
    pub fn validate(&self) -> Result<()> {
        if self.id == 0
            || self.label.trim().is_empty()
            || self.label.len() > 128
            || self.label.contains('\0')
            || !self.beat.is_finite()
            || self.beat < 0.0
            || self.color.len() > 32
            || self.color.contains('\0')
            || self
                .end_beat
                .is_some_and(|end| !end.is_finite() || end <= self.beat)
        {
            bail!("invalid arrangement marker");
        }
        Ok(())
    }
}

/// Ticks per beat used by groove templates. Matches the engine clock
/// (`MusicalTime::TICKS_PER_BEAT`) and the MIDI quantizer, so a groove
/// point's ±240 tick clamp is one 16th note at 960 PPQN.
pub const GROOVE_TICKS_PER_BEAT: u64 = 960;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GroovePointContract {
    pub source_tick: u64,
    pub tick_offset: i32,
    #[serde(default = "one")]
    pub velocity_mult: f32,
}

/// A named groove template: per-grid-line timing/velocity offsets in
/// 960-PPQN ticks, persisted beside the markers. `length_ticks == 0`
/// keeps the legacy absolute semantics (points apply by absolute tick);
/// a positive length wraps the template every cycle.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GrooveMapContract {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub points: Vec<GroovePointContract>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub length_ticks: u64,
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

impl GrooveMapContract {
    pub fn validate(&self) -> Result<()> {
        if self.id == 0
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.contains('\0')
            || self.points.is_empty()
            || self.points.len() > 1_000_000
        {
            bail!("invalid groove template");
        }
        for (index, point) in self.points.iter().enumerate() {
            if !point.velocity_mult.is_finite()
                || !(0.0..=4.0).contains(&point.velocity_mult)
                || !(-240..=240).contains(&point.tick_offset)
            {
                bail!("invalid groove point in template {}", self.id);
            }
            if index > 0 && point.source_tick <= self.points[index - 1].source_tick {
                bail!(
                    "groove template {} points are not strictly increasing",
                    self.id
                );
            }
        }
        if self.length_ticks != 0
            && self
                .points
                .last()
                .is_some_and(|last| self.length_ticks <= last.source_tick)
        {
            bail!(
                "groove template {} length does not exceed its last point",
                self.id
            );
        }
        Ok(())
    }
}

/// One arranger track segment: a named time range the arranger surface
/// edits and the section primitives (move / delete / repeat) operate on.
/// Ranges are half-open `[start_sample, end_sample)` and never overlap.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArrangerSectionContract {
    pub id: u32,
    pub name: String,
    pub start_sample: u64,
    pub end_sample: u64,
}

impl ArrangerSectionContract {
    pub fn validate(&self) -> Result<()> {
        if self.id == 0
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.contains('\0')
            || self.end_sample <= self.start_sample
        {
            bail!("invalid arranger section");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenUtauTuningContract {
    #[serde(default = "default_tuning_value")]
    pub scoop: f32,
    #[serde(default = "default_tuning_value")]
    pub vibrato: f32,
    #[serde(default = "default_tuning_value")]
    pub dynamics: f32,
    #[serde(default = "default_tuning_value")]
    pub consonants: f32,
}

impl Default for OpenUtauTuningContract {
    fn default() -> Self {
        default_tuning()
    }
}

fn default_tuning_value() -> f32 {
    0.5
}
fn default_tuning() -> OpenUtauTuningContract {
    OpenUtauTuningContract {
        scoop: 0.35,
        vibrato: 0.45,
        dynamics: 0.60,
        consonants: 0.50,
    }
}

/// A recorded take available to the non-destructive comp editor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompTakeContract {
    pub id: u32,
    pub name: String,
    pub start_sample: u64,
    pub end_sample: u64,
    #[serde(default)]
    pub regions: Vec<CompTakeRegionContract>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompTakeRegionContract {
    pub track_id: u32,
    pub region_id: u32,
}

impl CompTakeContract {
    pub fn validate(&self) -> Result<()> {
        if self.id == 0
            || self.name.trim().is_empty()
            || self.name.contains('\0')
            || self.name.len() > 128
            || self.end_sample <= self.start_sample
            || self
                .regions
                .iter()
                .any(|region| region.track_id == 0 || region.region_id == 0)
            || self.regions.iter().enumerate().any(|(index, region)| {
                self.regions[..index]
                    .iter()
                    .any(|previous| previous == region)
            })
        {
            bail!("invalid comp take metadata");
        }
        Ok(())
    }
}

/// One non-destructive section selected from a recorded take.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompSegmentContract {
    pub take_id: u32,
    pub start_sample: u64,
    pub length_samples: u64,
    #[serde(default)]
    pub crossfade_samples: u32,
}

impl CompSegmentContract {
    pub fn validate(&self) -> Result<()> {
        if self.take_id == 0
            || self.length_samples == 0
            || self.crossfade_samples as u64 > self.length_samples
            || self.start_sample.checked_add(self.length_samples).is_none()
        {
            bail!("invalid comp segment bounds");
        }
        Ok(())
    }
}

fn zero() -> f32 {
    0.0
}
fn one() -> f32 {
    1.0
}
fn default_algorithm() -> String {
    "elastic".to_string()
}

include!("project_contracts_validation.rs");

#[cfg(test)]
#[path = "project_contracts_tests.rs"]
mod project_contracts_tests;
