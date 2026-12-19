use crate::hardware_insert::HardwareInsert;
use crate::harmonic::ChordEvent;
use crate::midi::{MIDIEvent, MIDIEventKind};
use crate::persistence::{ProjectMetadata, SovereignPersistence};
use crate::project_contracts::{
    validate_contracts, AudioRouteContract, AutomationPointContract, ClipControllerEventContract,
    CompSegmentContract, CompTakeContract, FeedbackRouteContract, FreezeArtifactContract,
    GrooveMapContract, HitpointContract, MacroMappingContract, MarkerContract,
    MidiLearnMappingContract, MidiNoteContract, OpenUtauVocalContract, PluginFormat,
    PluginInstanceContract, RenderTargetContract, SidechainRouteContract, TempoEventContract,
    TimeSignatureEventContract, TrackStackBaseVolumeContract, TrackStackContract, VcaGroupContract,
    WarpMarkerContract, PROJECT_CONTRACT_VERSION,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use uuid::Uuid;

pub const PROJECT_SCHEMA_VERSION: u32 = 1;
pub const PLUGIN_STATE_SCHEMA_VERSION: u32 = 1;

/// Return stable JSON pointer paths whose values differ between revisions.
pub fn diff_project_json(previous: &serde_json::Value, current: &serde_json::Value) -> Vec<String> {
    fn walk(a: &serde_json::Value, b: &serde_json::Value, path: &str, out: &mut Vec<String>) {
        match (a, b) {
            (serde_json::Value::Object(left), serde_json::Value::Object(right)) => {
                let mut keys: Vec<&String> = left.keys().chain(right.keys()).collect();
                keys.sort();
                keys.dedup();
                for key in keys {
                    let child = format!("{}/{}", path, key.replace('~', "~0").replace('/', "~1"));
                    match (left.get(key), right.get(key)) {
                        (Some(x), Some(y)) => walk(x, y, &child, out),
                        _ => out.push(child),
                    }
                }
            }
            (serde_json::Value::Array(left), serde_json::Value::Array(right)) => {
                if left.len() != right.len() {
                    out.push(format!("{}/length", path));
                }
                for i in 0..left.len().min(right.len()) {
                    walk(&left[i], &right[i], &format!("{}/{}", path, i), out);
                }
            }
            _ if a != b => out.push(if path.is_empty() {
                "/".into()
            } else {
                path.into()
            }),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(previous, current, "", &mut out);
    out
}

// These are aggregate admission limits, not performance tuning knobs.  They
// keep a malformed or accidentally enormous project from forcing the native
// hydration path to allocate unbounded memory before it can reject it.
pub const MAX_PROJECT_TRACKS: usize = 4_096;
pub const MAX_PROJECT_REGIONS: usize = 262_144;
pub const MAX_PROJECT_WARP_MARKERS: usize = 1_000_000;
pub const MAX_PROJECT_HITPOINTS: usize = 1_000_000;
pub const MAX_PROJECT_HITPOINTS_PER_REGION: usize = 100_000;
pub const MAX_PROJECT_CLIP_CONTROLLER_EVENTS: usize = 1_000_000;
pub const MAX_PROJECT_CLIP_CONTROLLER_EVENTS_PER_LANE: usize = 100_000;
pub const MAX_PROJECT_PLUGIN_INSTANCES: usize = 16_384;
pub const MAX_PROJECT_STATE_BYTES: usize = 512 * 1024 * 1024;
pub const MAX_PLUGIN_PARAMETERS: usize = 65_536;
pub const MAX_PROJECT_STRING_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_PROJECT_MIDI_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_PROJECT_COMP_TAKES: usize = 16_384;
pub const MAX_PROJECT_COMP_SEGMENTS: usize = 262_144;
pub const MAX_FREEZE_SAMPLES: u64 = 64 * 1024 * 1024;
pub const MAX_FREEZE_CACHE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectDocument {
    pub schema_version: u32,
    #[serde(default = "default_contract_version")]
    pub contract_version: u32,
    /// Stable identity independent of the project's filesystem path.
    #[serde(default = "new_project_id")]
    pub project_id: String,
    pub metadata: ProjectMetadata,
    pub sample_rate: f64,
    #[serde(default = "default_master_gain")]
    pub master_gain: f32,
    #[serde(default)]
    pub cycle_start_sample: u64,
    #[serde(default)]
    pub cycle_end_sample: u64,
    #[serde(default)]
    pub cycle_enabled: bool,
    /// Independent punch-in point, in samples. `None` until the user sets
    /// one; skipped when unset so legacy documents stay byte-identical
    /// (the cycle fields above predate that convention and always emit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub punch_start_sample: Option<u64>,
    /// Independent punch-out point, in samples.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub punch_end_sample: Option<u64>,
    /// Whether recording punches in/out at the punch points instead of
    /// deriving the window from the cycle range.
    #[serde(default, skip_serializing_if = "crate::project_contracts::is_false")]
    pub punch_enabled: bool,
    #[serde(default)]
    pub metronome_enabled: bool,
    pub tracks: Vec<ProjectTrack>,
    /// Track IDs whose signal path is a Bus but whose user-facing role is Aux.
    #[serde(default)]
    pub aux_track_ids: Vec<u32>,
    pub regions: Vec<ProjectRegion>,
    #[serde(default)]
    pub plugin_instances: Vec<PluginInstanceContract>,
    #[serde(default)]
    pub midi_learn_mappings: Vec<MidiLearnMappingContract>,
    #[serde(default)]
    pub midi_notes: Vec<MidiNoteContract>,
    /// Musical chord-track events used by the composition view and generators.
    #[serde(default)]
    pub chord_track: Vec<ChordEvent>,
    /// Sample-accurate control-plane MIDI, including bounded SysEx and MIDI
    /// 2.0 events.  Scheduled notes remain a separate musical model, while
    /// this stream preserves automation/controller messages across save,
    /// history checkout, and application restart.
    #[serde(default)]
    pub midi_events: Vec<MIDIEvent>,
    #[serde(default)]
    pub tempo_events: Vec<TempoEventContract>,
    #[serde(default)]
    pub time_signature_events: Vec<TimeSignatureEventContract>,
    #[serde(default)]
    pub macro_mappings: Vec<MacroMappingContract>,
    /// Normalized native Macro control values. Empty legacy vectors hydrate as
    /// all-zero; new documents persist all 128 slots to avoid project-switch loss.
    #[serde(default)]
    pub macro_values: Vec<f32>,
    #[serde(default)]
    pub warp_markers: Vec<WarpMarkerContract>,
    #[serde(default)]
    pub render_targets: Vec<RenderTargetContract>,
    #[serde(default)]
    pub freeze_artifacts: Vec<FreezeArtifactContract>,
    #[serde(default)]
    pub sidechain_routes: Vec<SidechainRouteContract>,
    #[serde(default)]
    pub feedback_routes: Vec<FeedbackRouteContract>,
    #[serde(default)]
    pub audio_routes: Vec<AudioRouteContract>,
    /// UI-owned physical input selections for recordable tracks. Empty means
    /// use the default input until the user chooses a route.
    #[serde(default)]
    pub audio_input_assignments: Vec<TrackAudioInputAssignment>,
    /// Step-sequencer display and grid settings scoped to a single MIDI region.
    /// MIDI notes remain ordinary notes; this contract only records how the
    /// region is presented and edited in the pattern lane view.
    #[serde(default)]
    pub step_sequencer_patterns: Vec<StepSequencerPatternContract>,
    #[serde(default)]
    pub openutau_vocals: Vec<OpenUtauVocalContract>,
    #[serde(default)]
    pub comp_takes: Vec<CompTakeContract>,
    #[serde(default)]
    pub comp_segments: Vec<CompSegmentContract>,
    #[serde(default)]
    pub track_stacks: Vec<TrackStackContract>,
    /// Unscaled fader values before Track Stack gain. Empty means a legacy
    /// document, which falls back to deriving values from post-stack faders.
    #[serde(default)]
    pub track_stack_base_volumes: Vec<TrackStackBaseVolumeContract>,
    #[serde(default)]
    pub markers: Vec<MarkerContract>,
    /// Authored repeat sections (batch 572), independent of the
    /// transport cycle. Empty in legacy documents; skipped on
    /// serialize while empty so those files stay byte-identical.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repeat_sections: Vec<crate::project_contracts::RepeatSectionContract>,
    /// Custom drum-lane name overrides (batch 602), keyed by
    /// pitch in canonical order. Empty in legacy documents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drum_lane_names: Vec<crate::project_contracts::DrumLaneNameContract>,
    /// Key-signature timeline (batch 477): strictly increasing
    /// beats; empty in legacy documents (the derived single
    /// project signature applies everywhere) and skipped on
    /// serialize while empty so those files stay byte-identical.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub key_signature_events: Vec<crate::project_contracts::KeySignatureEventContract>,
    #[serde(default)]
    pub arranger_sections: Vec<crate::project_contracts::ArrangerSectionContract>,
    /// Groove templates. Empty in legacy documents; the
    /// skip-if-empty keeps those files byte-identical and old builds
    /// simply ignore the key when present (no deny_unknown_fields).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groove_templates: Vec<GrooveMapContract>,
    /// Transient hitpoints per region, in source-file samples. Empty in
    /// legacy documents; the skip-if-empty keeps those files
    /// byte-identical and old builds simply ignore the key when present.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hitpoints: Vec<HitpointContract>,
    /// Clip controller events (pitch bend and continuous controllers)
    /// per track lane. Empty in legacy documents; the skip-if-empty
    /// keeps those files byte-identical and old builds simply ignore
    /// the key when present, mirroring `hitpoints` above.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clip_controller_events: Vec<ClipControllerEventContract>,
    #[serde(default)]
    pub vca_groups: Vec<VcaGroupContract>,
    /// External hardware inserts are project-scoped routing contracts. The
    /// audio device layer may be unavailable during offline editing, so the
    /// routing and PDC intent must survive save/reload independently.
    #[serde(default)]
    pub hardware_inserts: Vec<HardwareInsert>,
    /// Canonical monitor/control-room state.  Older projects may still keep
    /// this in the adjacent sidecar; the loader falls back to that format.
    #[serde(default)]
    pub control_room: Option<crate::control_room::ControlRoomState>,
    /// Mixer snapshots are session state, not scratch memory: a saved
    /// project must recall its snapshots after reload. Ids inside the
    /// content are remapped to the fresh native graph at load time.
    #[serde(default)]
    pub mix_snapshots: Vec<crate::snapshots::MixSnapshot>,
    /// Bound ARA2 partner-document state, present when an ARA2 session
    /// was active at save time. Older documents omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ara2_document: Option<crate::ara2_protocol::Ara2DocumentSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectTrack {
    pub id: u32,
    pub name: String,
    pub track_type: String,
    pub volume: f32,
    pub pan: f32,
    /// 3D pan position. The engine clamps this to -100..=100 on the way in.
    #[serde(default)]
    pub spatial_x: f32,
    #[serde(default)]
    pub spatial_y: f32,
    #[serde(default)]
    pub spatial_z: f32,
    /// Per-track MIDI modifiers (Cubase-style): transpose semitones,
    /// velocity shift and velocity scale. Omitted when neutral so legacy
    /// documents stay byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi_transpose: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi_velocity_shift: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi_velocity_scale: Option<f32>,
    pub muted: bool,
    pub solo: bool,
    #[serde(default)]
    pub record_armed: bool,
    #[serde(default)]
    pub phase_invert: bool,
    /// Chord-track-follow opt-in for apply-on-demand pitch snapping
    /// (`apply_chord_follow_to_track`). Skip-if-false keeps legacy
    /// documents byte-identical; the running core mirrors the follower
    /// set in `TrackChordFollowContract` rows and overlays this flag
    /// at save time.
    #[serde(default, skip_serializing_if = "crate::project_contracts::is_false")]
    pub follow_chord_track: bool,
    /// Packed `0x00RRGGBB` track color (see
    /// [`crate::project_contracts::MAX_TRACK_COLOR`]). Skip-if-none keeps
    /// legacy documents byte-identical; the running core mirrors the
    /// colored tracks in `TrackVisualContract` rows and overlays this
    /// field at save time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    /// Hide this track in the arrangement. Purely a document/mirror
    /// attribute in this wave (arrange filtering is the UI wave); the
    /// native engine has no such field. Skip-if-false keeps legacy
    /// documents byte-identical, like `follow_chord_track` above.
    #[serde(default, skip_serializing_if = "crate::project_contracts::is_false")]
    pub hidden: bool,
    /// Input-monitor tri-state (0=Auto, 1=In, 2=Off; see
    /// [`crate::project_contracts::INPUT_MONITOR_MODE_AUTO`]). The
    /// engine stores the live value in each track's realtime runtime;
    /// this document field is its persisted form (skip-if-Auto keeps
    /// legacy documents byte-identical), overlaid from the engine /
    /// core mirror at save and pushed back into the engine at load.
    #[serde(default, skip_serializing_if = "crate::project_contracts::is_zero_u8")]
    pub input_monitor_mode: u8,
    /// Cubase-style deactivation (CPU offload): while set, the track
    /// produces no audio and runs no DSP/plugins — frozen playback
    /// included — but keeps all data, automation and settings;
    /// reactivation restores exactly. The engine stores the live flag
    /// in each track's realtime runtime; this document field is its
    /// persisted form (skip-if-false keeps legacy documents
    /// byte-identical), overlaid from the engine / core mirror at save
    /// and pushed back into the engine at load.
    #[serde(default, skip_serializing_if = "crate::project_contracts::is_false")]
    pub deactivated: bool,
    #[serde(default)]
    pub track_delay_samples: u32,
    #[serde(default)]
    pub volume_automation: Vec<AutomationPointContract>,
    #[serde(default)]
    pub pan_automation: Vec<AutomationPointContract>,
    #[serde(default)]
    pub track_delay_automation: Vec<AutomationPointContract>,
    /// Plugin parameter curves are scoped by both insert slot and the
    /// plugin-local parameter index (which is zero-based).
    #[serde(default)]
    pub plugin_automation: Vec<crate::plugin_parameters::PluginAutomationLane>,
    #[serde(default)]
    pub plugin_types: Vec<u32>,
    /// Bypass is part of the insert-slot state, not a property of the
    /// serialized plugin blob. Keep one entry per plugin slot so a reload
    /// cannot silently enable a plugin that was intentionally bypassed.
    #[serde(default)]
    pub plugin_bypasses: Vec<bool>,
    #[serde(default)]
    pub plugin_parameter_values: Vec<Vec<f32>>,
    #[serde(default)]
    pub plugin_states: Vec<Vec<u8>>,
    #[serde(default)]
    pub plugin_gui_states: Vec<Vec<u8>>,
    #[serde(default)]
    pub plugin_state_versions: Vec<u32>,
    #[serde(default)]
    pub sandbox_plugin_paths: Vec<String>,
    #[serde(default)]
    pub sandbox_plugin_states: Vec<Vec<u8>>,
    #[serde(default)]
    pub sandbox_plugin_state_versions: Vec<u32>,
    #[serde(default)]
    pub expression_map: Vec<crate::project_contracts::ExpressionMapEntry>,
    /// Rich expression map state is kept beside the MIDI 1.0 playback table.
    /// Older projects omit it and continue to use `expression_map` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression_map_pro: Option<crate::expression_map::ExpressionMapPro>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackAudioInputAssignment {
    pub track_id: u32,
    /// Stable CoreAudio device identity for these channel indices. Empty for
    /// offline projects and backends without a physical device UID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_uid: Option<String>,
    /// Human-readable endpoint label retained for reconnect guidance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// Zero-based input channel set. Width may be mono, stereo, or multichannel.
    pub channels: Vec<u16>,
}

impl TrackAudioInputAssignment {
    /// An explicit route only applies to the original endpoint and channel layout.
    pub fn is_available(&self, device_uid: &str, input_channels: u16) -> bool {
        self.device_uid
            .as_deref()
            .is_none_or(|uid| uid == device_uid)
            && self
                .channels
                .iter()
                .all(|channel| *channel < input_channels)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct StepSequencerPatternContract {
    pub track_id: u32,
    pub region_id: u32,
    #[serde(default = "default_step_sequencer_lane_pitches")]
    pub lane_pitches: [u8; 6],
    #[serde(default = "default_step_sequencer_resolution")]
    pub resolution: u8,
    #[serde(default)]
    pub feel: u8,
    /// Per-lane editable step window (batch 472): steps at or
    /// beyond a lane's length cannot gain new notes and REVERSE
    /// mirrors within the lane's own window. 128 (the full
    /// 8-page window) is the default every lane ships with;
    /// skipped on serialize so legacy documents stay unchanged.
    #[serde(
        default = "default_step_sequencer_lane_steps",
        skip_serializing_if = "is_full_step_sequencer_lane_steps"
    )]
    pub lane_steps: [u8; 6],
}

fn default_step_sequencer_lane_pitches() -> [u8; 6] {
    [36, 38, 42, 46, 40, 45]
}

fn default_step_sequencer_lane_steps() -> [u8; 6] {
    [128; 6]
}

fn is_full_step_sequencer_lane_steps(steps: &[u8; 6]) -> bool {
    steps.iter().all(|step| *step == 128)
}

fn default_step_sequencer_resolution() -> u8 {
    16
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectRegion {
    pub id: u32,
    pub track_id: u32,
    pub name: String,
    pub path: String,
    pub start: u64,
    pub length: u64,
    #[serde(default)]
    pub source_length: u64,
    /// Sample rate of the source media. Zero is accepted only for legacy
    /// project documents and resolves to the project's sample rate at load.
    #[serde(default)]
    pub source_sample_rate: u32,
    #[serde(default)]
    pub source_offset: u64,
    #[serde(default)]
    pub base_source_offset: u64,
    #[serde(default)]
    pub base_length: u64,
    /// Untrimmed timeline origin (samples) the layout writer emits as
    /// `base_start`. `None` only for legacy documents written before
    /// the field was carried by the JSON document path; the loader
    /// re-derives it for those (lossy after slip edits, hence the
    /// stored value is authoritative when present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_start: Option<u64>,
    pub muted: bool,
    /// A locked region refuses geometry edits in the engine. The flag is part
    /// of the region's editable state, so it has to be written or the lock is
    /// only a session convenience.
    #[serde(default)]
    pub locked: bool,
    pub clip_gain: f32,
    pub fade_in_samples: u64,
    pub fade_out_samples: u64,
    #[serde(default, skip_serializing_if = "is_default_fade_shape")]
    pub fade_in_shape: u8,
    #[serde(default, skip_serializing_if = "is_default_fade_shape")]
    pub fade_out_shape: u8,
    #[serde(default = "default_warp_ratio")]
    pub warp_ratio: f64,
    #[serde(default)]
    pub pitch_preserve_warp: bool,
    #[serde(default)]
    pub pitch_semitones: f32,
    #[serde(default)]
    pub reverse: bool,
    #[serde(default = "default_loop_count")]
    pub loop_count: u32,
    /// Shared edit group for phase-coherent multi-microphone audio operations.
    #[serde(default)]
    pub sync_group: u32,
    /// Non-destructive processing steps applied to this region. Ordered as
    /// appended; the id is the project-facing identity of each step.
    #[serde(default)]
    pub processing_history: Vec<ProjectEventStep>,
    /// Per-range clip gain and fades. These live in the region's clip-edit
    /// store; the native layout already carried them, but the project file
    /// did not, so every save dropped them.
    #[serde(default)]
    pub range_edits: Vec<ProjectRangeEdit>,
    /// VariAudio pitch/formant curves. The engine's note store owns them and
    /// the native layout persisted them, but the project document did not.
    #[serde(default)]
    pub audio_note_segments: Vec<ProjectAudioNoteSegment>,
}

/// A gain/fade envelope over `[start, end)` of a region's source timeline.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectRangeEdit {
    pub start: u64,
    pub end: u64,
    pub gain: f32,
    pub fade_in: u64,
    pub fade_out: u64,
}

/// One VariAudio note segment, in seconds from the region source start.
///
/// The field names match the native layout JSON so one decoder serves both.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectAudioNoteSegment {
    #[serde(rename = "start")]
    pub start_seconds: f64,
    #[serde(rename = "end")]
    pub end_seconds: f64,
    pub detected_pitch_cents: f64,
    pub pitch_offset_cents: f64,
    pub formant_offset_cents: f64,
    #[serde(default)]
    pub anchors: Vec<ProjectAudioNoteAnchor>,
}

/// One point on a VariAudio pitch or formant curve.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectAudioNoteAnchor {
    #[serde(rename = "position")]
    pub position_seconds: f64,
    pub pitch_cents: f64,
    pub formant_cents: f64,
}

/// One non-destructive processing step recorded on a region.
///
/// Mirrors `hirari::editing::EventProcessingStep` on the C++ side and the
/// `HirariProjectEventStepView` rows in the project file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectEventStep {
    pub id: u32,
    pub operation: String,
    pub parameter: f32,
    #[serde(default = "default_step_enabled")]
    pub enabled: bool,
}

fn default_step_enabled() -> bool {
    true
}

include!("project_bundles.rs");
include!("project_hydration.rs");
include!("project_validation.rs");
include!("project_mutations.rs");

fn default_contract_version() -> u32 {
    PROJECT_CONTRACT_VERSION
}

fn new_project_id() -> String {
    Uuid::new_v4().to_string()
}

#[derive(Debug, Deserialize)]
struct LayoutTrack {
    id: u32,
    #[serde(default)]
    name: String,
    #[serde(rename = "type", default = "default_track_type")]
    track_type: String,
    #[serde(default = "default_volume")]
    volume: f32,
    #[serde(default)]
    pan: f32,
    #[serde(default)]
    spatial_x: f32,
    #[serde(default)]
    spatial_y: f32,
    #[serde(default)]
    spatial_z: f32,
    #[serde(default)]
    midi_transpose: Option<f32>,
    #[serde(default)]
    midi_velocity_shift: Option<f32>,
    #[serde(default)]
    midi_velocity_scale: Option<f32>,
    #[serde(default, alias = "mute")]
    muted: bool,
    #[serde(default)]
    solo: bool,
    #[serde(default, alias = "recordArmed")]
    record_armed: bool,
    #[serde(default, alias = "phaseInvert")]
    phase_invert: bool,
    #[serde(default)]
    follow_chord_track: bool,
    #[serde(default)]
    color: Option<u32>,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    input_monitor_mode: u8,
    #[serde(default)]
    deactivated: bool,
    #[serde(default, alias = "trackDelaySamples")]
    track_delay_samples: u32,
    #[serde(default)]
    frozen: bool,
    #[serde(default)]
    frozen_total_samples: u64,
    #[serde(default)]
    frozen_sample_rate: u32,
    #[serde(default)]
    frozen_path: String,
    #[serde(default)]
    volume_automation: Vec<AutomationPointContract>,
    #[serde(default)]
    pan_automation: Vec<AutomationPointContract>,
    #[serde(default, alias = "trackDelayAutomation")]
    track_delay_automation: Vec<AutomationPointContract>,
    #[serde(default)]
    plugin_automation: Vec<crate::plugin_parameters::PluginAutomationLane>,
    #[serde(default)]
    plugin_types: Vec<u32>,
    #[serde(
        default,
        rename = "plugin_bypass",
        alias = "pluginBypass",
        alias = "plugin_bypasses"
    )]
    plugin_bypasses: Vec<bool>,
    #[serde(default, alias = "pluginParameterValues")]
    plugin_parameter_values: Vec<Vec<f32>>,
    #[serde(default)]
    plugin_state_hex: Vec<String>,
    #[serde(default)]
    plugin_gui_state_hex: Vec<String>,
    #[serde(default)]
    plugin_state_versions: Vec<u32>,
    #[serde(default)]
    sandbox_plugin_paths: Vec<String>,
    #[serde(default)]
    sandbox_plugin_state_hex: Vec<String>,
    #[serde(default)]
    sandbox_plugin_state_versions: Vec<u32>,
    #[serde(default)]
    expression_map: Vec<crate::project_contracts::ExpressionMapEntry>,
    #[serde(default)]
    expression_map_pro: Option<crate::expression_map::ExpressionMapPro>,
    #[serde(default)]
    sidechain_routes: Vec<SidechainRouteContract>,
    #[serde(default)]
    feedback_routes: Vec<FeedbackRouteContract>,
    #[serde(default)]
    regions: Vec<LayoutRegion>,
}

fn decode_hex(value: &str) -> Result<Vec<u8>> {
    if !value.len().is_multiple_of(2) {
        bail!("plugin state hex has odd length");
    }
    let mut bytes = Vec::with_capacity(value.len() / 2);
    for pair in value.as_bytes().as_chunks::<2>().0 {
        let high = (pair[0] as char)
            .to_digit(16)
            .ok_or_else(|| anyhow::anyhow!("plugin state contains invalid hex"))?;
        let low = (pair[1] as char)
            .to_digit(16)
            .ok_or_else(|| anyhow::anyhow!("plugin state contains invalid hex"))?;
        bytes.push(((high << 4) | low) as u8);
    }
    Ok(bytes)
}

fn state_versions(versions: &[u32], state_count: usize) -> Result<Vec<u32>> {
    if versions.is_empty() {
        return Ok(vec![PLUGIN_STATE_SCHEMA_VERSION; state_count]);
    }
    if versions.len() != state_count {
        bail!("plugin state version count does not match state count");
    }
    versions
        .iter()
        .map(|version| match *version {
            // Version zero was the pre-versioned raw plugin blob. Its wire
            // bytes are unchanged, so migration is metadata-only and safe.
            0 | PLUGIN_STATE_SCHEMA_VERSION => Ok(PLUGIN_STATE_SCHEMA_VERSION),
            other => bail!("unsupported plugin state version {other}"),
        })
        .collect()
}

fn plugin_bypasses(values: &[bool], plugin_count: usize) -> Result<Vec<bool>> {
    if values.is_empty() {
        return Ok(vec![false; plugin_count]);
    }
    if values.len() != plugin_count {
        bail!("plugin bypass/type counts differ");
    }
    Ok(values.to_vec())
}

fn plugin_parameter_values(values: &[Vec<f32>], plugin_count: usize) -> Result<Vec<Vec<f32>>> {
    if values.is_empty() {
        return Ok(vec![Vec::new(); plugin_count]);
    }
    if values.len() != plugin_count {
        bail!("plugin parameter/type counts differ");
    }
    if values
        .iter()
        .any(|parameters| parameters.len() > MAX_PLUGIN_PARAMETERS)
    {
        bail!("plugin parameter values exceed aggregate limit");
    }
    Ok(values.to_vec())
}

#[derive(Debug, Deserialize)]
struct LayoutRegion {
    id: u32,
    #[serde(default)]
    name: String,
    path: String,
    start: u64,
    len: u64,
    #[serde(default)]
    source_length: u64,
    #[serde(default)]
    source_sample_rate: u32,
    #[serde(default)]
    source_offset: u64,
    #[serde(default)]
    base_source_offset: u64,
    #[serde(default)]
    base_length: u64,
    #[serde(default)]
    base_start: Option<u64>,
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    locked: bool,
    #[serde(default = "default_volume")]
    clip_gain: f32,
    #[serde(default)]
    fade_in_samples: u64,
    #[serde(default)]
    fade_out_samples: u64,
    #[serde(default)]
    fade_in_shape: u8,
    #[serde(default)]
    fade_out_shape: u8,
    #[serde(default = "default_warp_ratio")]
    warp_ratio: f64,
    #[serde(default)]
    pitch_preserve_warp: bool,
    #[serde(default)]
    pitch_semitones: f32,
    #[serde(default)]
    reverse: bool,
    #[serde(default = "default_loop_count")]
    loop_count: u32,
    #[serde(default)]
    sync_group: u32,
    #[serde(default)]
    warp_markers: Vec<LayoutWarpMarker>,
    /// Processing steps are carried through the layout JSON so a save/load
    /// round trip keeps them. The engine's own store is authoritative; this
    /// is the transport representation.
    #[serde(default)]
    processing_history: Vec<ProjectEventStep>,
    #[serde(default)]
    range_edits: Vec<ProjectRangeEdit>,
    #[serde(default)]
    audio_note_segments: Vec<ProjectAudioNoteSegment>,
}

#[derive(Debug, Deserialize)]
struct LayoutWarpMarker {
    source_sample: u64,
    timeline_sample: u64,
    #[serde(default)]
    transient: bool,
}

fn default_track_type() -> String {
    "Audio".to_string()
}

fn default_volume() -> f32 {
    1.0
}

fn default_master_gain() -> f32 {
    1.0
}

fn default_warp_ratio() -> f64 {
    1.0
}

fn default_loop_count() -> u32 {
    1
}

fn is_default_fade_shape(value: &u8) -> bool {
    *value == 0
}

fn plugin_format_for_path(path: &str) -> PluginFormat {
    match std::path::Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase())
        .as_deref()
    {
        Some("clap") => PluginFormat::Clap,
        Some("vst3") => PluginFormat::Vst3,
        Some("component") => PluginFormat::AudioUnit,
        _ => PluginFormat::BuiltIn,
    }
}

include!("project_tests.rs");
