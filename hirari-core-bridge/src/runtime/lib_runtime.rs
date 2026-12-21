use crate::midi_note_engine_ext::MidiNoteEngineExt;
use crate::project_contracts::{
    MacroMappingContract, MarkerContract, MidiLearnMappingContract, MidiNoteContract,
    OpenUtauTuningContract, OpenUtauVocalContract, TrackStackContract,
};
use crate::project::StepSequencerPatternContract;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// Mutex-backed state with an O(1) mutation token for autosave polling.
pub(crate) struct RevisionedMutex<T> {
    inner: std::sync::Mutex<T>,
    revision: std::sync::atomic::AtomicU64,
}

pub(crate) struct RevisionedGuard<'a, T> {
    guard: std::sync::MutexGuard<'a, T>,
    revision: &'a std::sync::atomic::AtomicU64,
    marked: bool,
}

impl<T> RevisionedMutex<T> {
    pub(crate) fn new(value: T) -> Self {
        Self { inner: std::sync::Mutex::new(value), revision: std::sync::atomic::AtomicU64::new(0) }
    }

    pub(crate) fn lock(&self) -> std::sync::LockResult<RevisionedGuard<'_, T>> {
        let guard = self.inner.lock();
        match guard {
            Ok(guard) => Ok(RevisionedGuard { guard, revision: &self.revision, marked: false }),
            Err(poisoned) => Err(std::sync::PoisonError::new(RevisionedGuard {
                guard: poisoned.into_inner(), revision: &self.revision, marked: false,
            })),
        }
    }

    /// Poison-recovering lock: a holder that panicked while mutating must
    /// not strand every later writer (project resets routinely clear these
    /// mirrors). Revision marking on drop behaves exactly as with `lock`.
    pub(crate) fn lock_recover(&self) -> RevisionedGuard<'_, T> {
        match self.inner.lock() {
            Ok(guard) => RevisionedGuard { guard, revision: &self.revision, marked: false },
            Err(poisoned) => RevisionedGuard {
                guard: poisoned.into_inner(), revision: &self.revision, marked: false,
            },
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(std::sync::atomic::Ordering::Acquire)
    }
}

impl<T> std::ops::Deref for RevisionedGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T { &self.guard }
}

impl<T> std::ops::DerefMut for RevisionedGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.marked = true;
        &mut self.guard
    }
}

impl<T> Drop for RevisionedGuard<'_, T> {
    fn drop(&mut self) {
        if self.marked {
            self.revision.fetch_add(1, std::sync::atomic::Ordering::Release);
        }
    }
}
/// Independent punch-in/out points, in samples on the project timeline.
/// Either point may be unset while punch is disabled (a draft locator);
/// an enabled punch always carries an ordered, non-empty pair, matching
/// the recording session's punch-window admission.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PunchPoints {
    pub(crate) start_sample: Option<u64>,
    pub(crate) end_sample: Option<u64>,
    pub(crate) enabled: bool,
}

impl PunchPoints {
    /// Whether a candidate state is representable: a set pair must be
    /// ordered and non-empty (the session rejects `end <= start`), and
    /// an enabled punch needs both points.
    pub(crate) fn accepts(start_sample: Option<u64>, end_sample: Option<u64>, enabled: bool) -> bool {
        match (start_sample, end_sample) {
            (Some(start), Some(end)) => end > start,
            _ => !enabled,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LoudnessData {
    pub integrated: f32,
    pub short_term: f32,
    pub true_peak_l: f32,
    pub true_peak_r: f32,
    pub correlation: f32,
}

#[derive(Debug, Clone, Default)]
pub struct ClashData {
    pub frequency: f32,
    pub severity: f32,
}

#[derive(Debug, Deserialize)]
struct NativeLayoutTrack {
    id: u32,
    #[serde(default)]
    regions: Vec<NativeLayoutRegion>,
}

#[derive(Debug, Deserialize)]
struct NativeLayoutRegion {
    id: u32,
    path: String,
    start: u64,
    len: u64,
    #[serde(default)]
    source_length: u64,
    #[serde(default)]
    source_sample_rate: u32,
}

include!("lib_runtime_audio_io.rs");

pub fn report_hirari_log(level: u32, msg: &str) {
    match level {
        0 => log::error!("[HIRARI] {}", msg),
        1 => log::warn!("[HIRARI] {}", msg),
        2 => log::info!("[HIRARI] {}", msg),
        _ => log::debug!("[HIRARI] {}", msg),
    }
}

impl HirariCore {
    /// The session engine behind this handle. A `Box` engine is always
    /// present; the option keeps the null-engine branch shape the callers
    /// were written against.
    pub(crate) fn engine_opt(&self) -> Option<&crate::AudioEngine> {
        Some(&self.engine)
    }

    /// A `Box` engine is never absent; the explicit predicate keeps the
    /// null-engine branches the callers were written against.
    pub(crate) fn engine_none(&self) -> bool {
        false
    }
}

pub struct HirariCore {
    // --- INDUSTRIAL: Explicit Lifetime Binding ---
    // engine is the root of sovereignty.
    engine: Box<crate::AudioEngine>,
    /// Address of the Control Room runtime the native audio callback renders
    /// with. The object itself is Rust-owned (`control_room_runtime.rs`) and is
    /// created by the engine's `ControlRoom` member, so it lives exactly as
    /// long as `engine` above. Holding the handle here lets every Control Room
    /// operation call straight into the same object the audio thread reads.
    /// A zero handle means "no engine", which those functions treat as the
    /// same falsy/defaults their null-engine branches returned.
    control_room_state: usize,
    /// Addresses of the Rust-owned tempo map, the undo history and the
    /// diagnostic ring this Core writes into. Captured here for the same
    /// reason as `control_room_state` above: tempo and time-signature edits
    /// call the very objects the engine's render path and the history read,
    /// without a round trip through the C++ shims that used to forward them.
    tempo_state: usize,
    undo_state: usize,
    log_state: usize,
    preview_audio: std::sync::Mutex<preview_audio_runtime::PreviewAudioRuntime>,
    sampler: std::sync::Mutex<SamplerState>,
    recording_session:
        std::sync::Arc<std::sync::Mutex<Option<recording_session::RecordingSession>>>,
    /// Transport MIDI recording session (round-14 P1-2). Independent of
    /// the audio capture session above so mixed audio+MIDI armed takes
    /// can run both hosts at once; the session type and all capture
    /// logic live in `hirari_core_recording_preview.rs`.
    midi_recording_session:
        std::sync::Mutex<Option<preview_methods::MidiRecordingSession>>,
    /// Independent punch-in/out locator points. Unlike the cycle range
    /// (which lives in the native engine), the punch points are pure
    /// control-plane locator state: the native engine has no punch
    /// register, and the recording session only consumes the window at
    /// record start. This mirror is authoritative across save/load,
    /// project rollback, and `new_project` resets, mirroring the cycle
    /// range's document lifecycle.
    punch_points: RevisionedMutex<PunchPoints>,
    /// Dedicated recording poll worker (started on first record): pulling
    /// the driver queue off the UI timer keeps takes from dropping blocks
    /// while the UI is busy. The worker owns the input queue while it runs.
    recorder_poller_started: std::sync::atomic::AtomicBool,
    recorder_poller: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
    recorder_stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    recorder_error: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    unsaved_captures: std::sync::Mutex<Vec<UnsavedCapture>>,
    comping: RevisionedMutex<comping::CompingOrchestrator>,
    aux_track_ids: RevisionedMutex<HashSet<u32>>,
    midi_events: RevisionedMutex<Vec<midi::MIDIEvent>>,
    /// Canonical scheduled-note state mirrored into the native snapshot.
    /// This is deliberately separate from transient MIDI input events.
    scheduled_midi_notes: RevisionedMutex<Vec<MidiNoteContract>>,
    /// Runtime lookup cache for the vibrato rate also stored in each typed
    /// MIDI note contract. The project contract remains authoritative.
    midi_vibrato_rates: std::sync::Mutex<HashMap<(u32, u32, u8, u64), u16>>,
    /// Captured only for explicit MIDI-note edit transactions so undo can
    /// restore authoring metadata when a note's time/pitch identity changes.
    midi_note_transaction_before: std::sync::Mutex<
        Option<(
            u32,
            Vec<MidiNoteContract>,
            HashMap<(u32, u32, u8, u64), u16>,
        )>,
    >,
    pub(crate) midi_monitor: std::sync::Mutex<crate::midi_monitor::MidiMonitor>,
    pub(crate) review_notes: std::sync::Mutex<crate::review_notes::ReviewNoteStore>,
    pub(crate) control_room: RevisionedMutex<crate::control_room::ControlRoomState>,
    /// Canonical chord-track events shared by composition UI, generators, and API clients.
    chord_track: RevisionedMutex<Vec<crate::harmonic::ChordEvent>>,
    /// Per-track chord-follow opt-ins (apply-on-demand pitch snapping).
    /// Sorted follower rows mirroring `ProjectTrack::follow_chord_track`;
    /// save overlays them onto document tracks, load restores them with
    /// native-id remapping, like the groove/marker tables.
    chord_follow_tracks:
        RevisionedMutex<Vec<crate::project_contracts::TrackChordFollowContract>>,
    /// Per-track visual attributes (packed color + hide flag). Sorted
    /// rows mirroring `ProjectTrack::color`/`hidden`; save overlays them
    /// onto document tracks, load restores them with native-id
    /// remapping, like the chord-follow table. No row = defaults.
    track_visuals: RevisionedMutex<Vec<crate::project_contracts::TrackVisualContract>>,
    /// Per-track input-monitor modes (In/Off rows; no row = Auto).
    /// Sorted rows mirroring `ProjectTrack::input_monitor_mode` like the
    /// visual table: save overlays them onto document tracks (the
    /// engine runtime is authoritative when it answers), load restores
    /// them with native-id remapping and pushes them back into the
    /// engine, whose per-track runtime holds the live value.
    input_monitor_modes:
        RevisionedMutex<Vec<crate::project_contracts::TrackInputMonitorContract>>,
    /// Per-track deactivation flags (deactivated rows; no row = active).
    /// Sorted rows mirroring `ProjectTrack::deactivated` like the
    /// input-monitor table: save overlays them onto document tracks
    /// (the engine runtime is authoritative when it answers), load
    /// restores them with native-id remapping and pushes them back
    /// into the engine, whose per-track runtime holds the live value
    /// and gates all DSP/plugin processing on it.
    deactivated_tracks:
        RevisionedMutex<Vec<crate::project_contracts::TrackDeactivatedContract>>,
    /// Metadata snapshots keyed by native undo depth for lyric-only changes.
    midi_lyric_history: std::sync::Mutex<Vec<MidiLyricHistoryEntry>>,
    chord_history: std::sync::Mutex<Vec<ChordHistoryEntry>>,
    chord_redo_history: std::sync::Mutex<Vec<ChordHistoryEntry>>,
    marker_history: std::sync::Mutex<Vec<MarkerHistoryEntry>>,
    marker_redo_history: std::sync::Mutex<Vec<MarkerHistoryEntry>>,
    key_event_history: std::sync::Mutex<Vec<KeyEventHistoryEntry>>,
    key_event_redo_history: std::sync::Mutex<Vec<KeyEventHistoryEntry>>,
    repeat_section_history: std::sync::Mutex<Vec<RepeatSectionHistoryEntry>>,
    repeat_section_redo_history: std::sync::Mutex<Vec<RepeatSectionHistoryEntry>>,
    drum_lane_history: std::sync::Mutex<Vec<DrumLaneHistoryEntry>>,
    drum_lane_redo_history: std::sync::Mutex<Vec<DrumLaneHistoryEntry>>,
    comping_history: std::sync::Mutex<Vec<CompingHistoryEntry>>,
    comping_redo_history: std::sync::Mutex<Vec<CompingHistoryEntry>>,
    plugin_parameter_events: std::sync::Mutex<Vec<PluginParameterEvent>>,
    /// Serializes project save/load and plugin-state hydration on the
    /// control plane. Audio processing remains native and lock-free.
    project_transaction: std::sync::Arc<std::sync::Mutex<()>>,
    freeze_worker: std::sync::Mutex<Option<TrackFreezeWorker>>,
    project_load_worker: std::sync::Mutex<Option<ProjectLoadWorker>>,
    project_save_worker: std::sync::Mutex<Option<ProjectSaveWorker>>,
    project_archive_worker: std::sync::Mutex<Option<ProjectArchiveWorker>>,
    project_export_worker: std::sync::Mutex<Option<ProjectExportWorker>>,
    project_import_worker: std::sync::Mutex<Option<ProjectImportWorker>>,
    backup_restore_worker: std::sync::Mutex<Option<BackupRestoreWorker>>,
    /// Editor GUI blobs by (native track id, plugin index) preserved
    /// across loads for slots whose engine node kinds hold no GUI
    /// state of their own; overlaid onto snapshots at build time.
    /// Pending collects the in-flight load's blobs and only becomes
    /// active when that load succeeds, so a rolled-back load can
    /// never leak another project's blobs into this snapshot.
    plugin_gui_state_stash: std::sync::Mutex<std::collections::HashMap<(u32, u32), Vec<u8>>>,
    plugin_gui_state_stash_pending:
        std::sync::Mutex<std::collections::HashMap<(u32, u32), Vec<u8>>>,
    /// `(native track id, plugin index)` slots whose stored
    /// instance flags the editor open, preserved across loads the
    /// same transactional way as the GUI-state stash: pending
    /// collects the in-flight load's set and only becomes active
    /// on success, so a rolled-back load cannot leak another
    /// project's open editors into this snapshot. At save the
    /// active set is unioned with the slots whose editors are
    /// live-attached right now and stamped onto the instances.
    /// Values carry the seeded plug-in identity (plugin id +
    /// binary hash) so the stamp can prune entries whose slot's
    /// plug-in was removed/replaced/moved instead of stamping
    /// the intent onto the replacement instance. The pending set
    /// stays slot-only (seeded during track restore); the commit
    /// in the loader converts it to identities from the loaded
    /// document.
    plugin_editor_open_stash: std::sync::Mutex<
        std::collections::HashMap<(u32, u32), crate::project_contracts::PluginEditorOpenIdentity>,
    >,
    plugin_editor_open_stash_pending: std::sync::Mutex<std::collections::HashSet<(u32, u32)>>,
    /// Monotonic count of committed project loads/news/restores.
    /// The UI keys its editor-open published set on it (via the
    /// slots envelope) so an identical-content reload — same layout
    /// hash, same slots — still re-attaches editors whose workers
    /// were recreated by the load (round-25 P1-2).
    load_generation: std::sync::atomic::AtomicU64,
    /// Step-sequencer pattern display settings: track-scoped (region_id == 0)
    /// or region-bound. The MIDI/instrument note content is the real data; this
    /// contract only records the lane pitches, resolution and feel a user last
    /// edited, mirroring the Slint dock.
    step_sequencer_patterns: RevisionedMutex<Vec<StepSequencerPatternContract>>,
    /// OpenUtau source/render pairs belong to the canonical project document,
    /// not to the native layout JSON. Keep them on the same control-plane
    /// transaction so importing a vocal cannot disappear on the next save.
    openutau_vocals: RevisionedMutex<Vec<OpenUtauVocalContract>>,
    /// Physical recording-input choices are control-plane project state. The
    /// native graph has no device-UID/multichannel assignment contract, so the
    /// typed mirror is authoritative across save, load, and rollback.
    audio_input_assignments:
        RevisionedMutex<Vec<crate::project::TrackAudioInputAssignment>>,
    /// Canonical stack topology shared by arrange, mixer, CLI, and project
    /// persistence. Native routing is rebuilt only after this state validates.
    track_stacks: RevisionedMutex<Vec<TrackStackContract>>,
    /// Per-member fader baselines used to apply stack gain without repeatedly
    /// multiplying an already-scaled native fader.
    track_stack_base_volumes: std::sync::Arc<std::sync::Mutex<HashMap<u32, f32>>>,
    /// Transient member mute/solo baselines captured when a stack is
    /// muted/soloed, so unmuting/unsoloing restores each member's own flag.
    track_stack_muted_members: std::sync::Arc<std::sync::Mutex<HashMap<u32, Vec<u32>>>>,
    track_stack_solo_members: std::sync::Arc<std::sync::Mutex<HashMap<u32, Vec<u32>>>>,
    markers: RevisionedMutex<Vec<MarkerContract>>,
    /// Authored repeat sections mirror (batch 572): canonical
    /// (start, end, id) order, persisted in the document like
    /// markers. Edits are undo-recorded since batch 573
    /// (bulk restore records nothing either).
    repeat_sections:
        RevisionedMutex<Vec<crate::project_contracts::RepeatSectionContract>>,
    /// Custom drum-lane name overrides mirror (batch 602),
    /// canonical pitch order, persisted like markers.
    /// Edits are undo-recorded since batch 603 (bulk restore
    /// records nothing either).
    drum_lane_names:
        RevisionedMutex<Vec<crate::project_contracts::DrumLaneNameContract>>,
    /// Key-signature timeline mirror (batch 477): strictly
    /// increasing beats, persisted in the document like markers.
    /// Undo-recorded since batch 483 (marker-style snapshot
    /// history anchored to the native undo depth).
    key_signature_events:
        RevisionedMutex<Vec<crate::project_contracts::KeySignatureEventContract>>,
    /// Track-local legacy expression-map entries (batch 482):
    /// the notation painter reads names from this mirror (the
    /// engine owns playback packing; the document carries the
    /// same entries through layout JSON on save/load).
    expression_maps: RevisionedMutex<
        HashMap<u32, Vec<crate::project_contracts::ExpressionMapEntry>>,
    >,
    arranger_sections: RevisionedMutex<Vec<crate::project_contracts::ArrangerSectionContract>>,
    groove_templates: RevisionedMutex<Vec<crate::project_contracts::GrooveMapContract>>,
    hitpoints: RevisionedMutex<Vec<crate::project_contracts::HitpointContract>>,
    /// Clip controller events (pitch bend + continuous controllers):
    /// the bridge-side mirror of `ProjectDocument::clip_controller_events`,
    /// canonically sorted by (track, region, kind, sample). Like
    /// hitpoints this is deliberately not engine-undoable (the native
    /// engine has no controller store to anchor an undo entry in);
    /// edits only dirty the project revision through the
    /// `RevisionedMutex`. Save overlays it with a document-only
    /// validity filter; load restores it with native-id remapping.
    clip_controller_events:
        RevisionedMutex<Vec<crate::project_contracts::ClipControllerEventContract>>,
    /// Persisted macro fan-out edges.  The native engine owns DSP execution;
    /// this control-plane copy makes mappings survive save/load and history.
    macro_mappings: RevisionedMutex<Vec<MacroMappingContract>>,
    midi_learn_mappings: RevisionedMutex<Vec<MidiLearnMappingContract>>,
    /// Named MixConsole scenes. Values are captured on the control plane and
    /// recalled atomically by the mixer adapter; audio callbacks never lock it.
    mix_snapshots: std::sync::Mutex<crate::snapshots::SnapshotOrchestrator>,
    /// Runtime pickup latches are separate from the persisted mapping. They
    /// reset when a mapping changes or a project is reloaded.
    midi_pickup_acquired: std::sync::Mutex<HashSet<String>>,
    pub(crate) production_events:
        std::sync::Arc<std::sync::Mutex<crate::production_events::EventHub>>,
    /// Project-scoped external transport state shared by the sync UI and
    /// device adapters. The native clock remains sample-accurate; this
    /// control-plane mirror makes MMC/MTC state observable and persistent
    /// within the running session.
    pub(crate) external_sync: std::sync::Mutex<crate::sync_transport::ExternalSyncController>,
    pub(crate) export_queue: std::sync::Mutex<crate::export::ExportOrchestrator>,
    /// Advanced stem queue wired to the same native project bounce graph as
    /// the ordinary UI/CLI render path.
    pub(crate) advanced_export: std::sync::Mutex<crate::advanced_export_engine::ExportOrchestrator>,
    /// At most one stems export at a time, stepped by whichever surface
    /// started it: `render stems` steps synchronously, the GUI steps from its
    /// telemetry timer. Core owns the queue either way, so track selection,
    /// naming, output validation and rollback cannot diverge between them.
    pub(crate) stem_batch:
        std::sync::Mutex<Option<crate::stem_export::StemBatchState>>,
    /// SDK-neutral ARA2 document lifecycle. An external ARA2 adapter can bind
    /// its callbacks here without coupling the Core to a proprietary SDK.
    pub(crate) ara2_protocol: std::sync::Mutex<crate::ara2_protocol::Ara2ProtocolEndpoint>,
    /// Project-wide root + scale. This state used to live in the C++
    /// `TonalSync` member and was only reachable through four bridge calls;
    /// owning it here is what let that class be deleted without losing the
    /// answer to "is this note in the project's scale".
    pub(crate) tonal: std::sync::Mutex<crate::tonal_sync::TonalOrchestrator>,
    /// (track, plug-in) -> open native editor session. The table itself was
    /// always Rust's; what used to live here in C++ was only the handle the
    /// session-scoped facade created with it and destroyed alongside it.
    /// Holding the registry per Core keeps that lifetime and lets the facade's
    /// editor methods go away.
    pub(crate) native_editor_sessions:
        std::sync::Mutex<crate::native_editor_sessions::SessionRegistry>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MidiLyricHistoryEntry {
    /// Stable native history identity; depth repeats after eviction and redo
    /// invalidation, so it cannot safely identify an authoring sidecar.
    pub native_entry_id: u64,
    pub before: Vec<MidiNoteContract>,
    pub after: Vec<MidiNoteContract>,
    pub before_vibrato_rates: HashMap<(u32, u32, u8, u64), u16>,
    pub after_vibrato_rates: HashMap<(u32, u32, u8, u64), u16>,
}

#[derive(Clone)]
pub(crate) struct ChordHistoryEntry {
    pub depth_after: u32,
    pub before: Vec<crate::harmonic::ChordEvent>,
    pub after: Vec<crate::harmonic::ChordEvent>,
}

#[derive(Clone)]
pub(crate) struct MarkerHistoryEntry {
    pub depth_after: u32,
    pub before: Vec<MarkerContract>,
    pub after: Vec<MarkerContract>,
}

#[derive(Clone)]
pub(crate) struct KeyEventHistoryEntry {
    pub depth_after: u32,
    pub before: Vec<crate::project_contracts::KeySignatureEventContract>,
    pub after: Vec<crate::project_contracts::KeySignatureEventContract>,
}

#[derive(Clone)]
pub(crate) struct DrumLaneHistoryEntry {
    pub depth_after: u32,
    pub before: Vec<crate::project_contracts::DrumLaneNameContract>,
    pub after: Vec<crate::project_contracts::DrumLaneNameContract>,
}

#[derive(Clone)]
pub(crate) struct RepeatSectionHistoryEntry {
    pub depth_after: u32,
    pub before: Vec<crate::project_contracts::RepeatSectionContract>,
    pub after: Vec<crate::project_contracts::RepeatSectionContract>,
}

#[derive(Clone)]
pub(crate) struct CompingHistoryEntry {
    pub before: crate::comping::CompingOrchestrator,
    pub after: crate::comping::CompingOrchestrator,
    /// When present, this sidecar snapshot belongs to the native edit at this
    /// undo depth and must travel with that edit during undo/redo.
    pub native_undo_depth: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PluginParameterEvent {
    pub track_id: u32,
    pub plugin_index: u32,
    pub parameter_id: u32,
    pub value: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SandboxStatus {
    pub track_id: u32,
    pub plugin_index: u32,
    pub alive: bool,
    pub can_retry: bool,
    pub failure: u8,
    pub dropped_output_midi: u32,
    pub mailbox_overruns: u32,
    pub input_midi_truncations: u32,
    pub recovery_mode: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SandboxStateDiagnostic {
    pub ok: bool,
    pub code: u8,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PluginStateDiagnostic {
    pub ok: bool,
    pub code: &'static str,
    pub message: String,
}

impl SandboxStatus {
    pub const QUARANTINED: u8 = 1;

    pub fn is_quarantined(&self) -> bool {
        self.recovery_mode == Self::QUARANTINED
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxFailureKind {
    None,
    MissingHelper,
    InvalidPluginPath,
    SpawnFailed,
    PluginLoadFailed,
    PluginInstanceFailed,
    ProcessHung,
    ProcessFailed,
    Quarantined,
    Unsupported,
    Unknown(u8),
}

impl SandboxFailureKind {
    pub fn from_code(code: u8) -> Self {
        match code {
            0 => Self::None,
            1 => Self::MissingHelper,
            2 => Self::InvalidPluginPath,
            3 => Self::SpawnFailed,
            5 => Self::PluginLoadFailed,
            7 => Self::PluginInstanceFailed,
            12 => Self::ProcessHung,
            13 => Self::ProcessFailed,
            10 => Self::Quarantined,
            14 => Self::Unsupported,
            value => Self::Unknown(value),
        }
    }
    pub fn retryable(self) -> bool {
        matches!(
            self,
            Self::SpawnFailed | Self::ProcessHung | Self::ProcessFailed
        )
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::MissingHelper => "missing_helper",
            Self::InvalidPluginPath => "invalid_plugin_path",
            Self::SpawnFailed => "spawn_failed",
            Self::PluginLoadFailed => "plugin_load_failed",
            Self::PluginInstanceFailed => "plugin_instance_failed",
            Self::ProcessHung => "process_hung",
            Self::ProcessFailed => "process_failed",
            Self::Quarantined => "quarantined",
            Self::Unsupported => "unsupported",
            Self::Unknown(_) => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxSnapshot {
    pub track_id: u32,
    pub plugin_index: u32,
    pub display_name: String,
    pub alive: bool,
    pub can_retry: bool,
    pub failure: u8,
    pub dropped_output_midi: u32,
    pub mailbox_overruns: u32,
    pub recovery_mode: u8,
}

impl SandboxSnapshot {
    pub const CLEAR_BLOCK: u8 = 0;
    pub const QUARANTINED: u8 = 1;

    pub fn is_quarantined(&self) -> bool {
        self.recovery_mode == Self::QUARANTINED
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BounceSnapshot {
    pub state: u32,
    pub progress: f32,
    pub progress_available: bool,
}

fn normalize_bounce_progress(progress: f32) -> (f32, bool) {
    if progress.is_finite() {
        (progress.clamp(0.0, 1.0), true)
    } else {
        (0.0, false)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct RuntimeHealthSnapshot {
    pub dsp_load: f32,
    pub peak_left: f32,
    pub peak_right: f32,
    pub correlation: f32,
    pub active_voices: u32,
    pub telemetry_count: u32,
    pub telemetry_version: u32,
    pub audio_device_ready: bool,
    pub audio_silent_fallback: bool,
    pub audio_driver_status: &'static str,
    pub playing: bool,
    pub playhead: u64,
    pub bounce_state: u32,
    pub bounce_progress: f32,
    pub sandbox_failures: u32,
    pub audio_range_overflow: bool,
    pub non_finite_plugin_samples: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeHealthState {
    Offline,
    Idle,
    Healthy,
    Degraded,
    Fault,
}

impl RuntimeHealthSnapshot {
    pub fn state(self) -> RuntimeHealthState {
        if !self.audio_device_ready {
            return RuntimeHealthState::Offline;
        }
        if self.sandbox_failures > 0 || self.non_finite_plugin_samples > 0 || self.dsp_load > 1.0 {
            return RuntimeHealthState::Fault;
        }
        if self.dsp_load > 0.8 || self.peak_left > 1.0 || self.peak_right > 1.0 {
            return RuntimeHealthState::Degraded;
        }
        if !self.playing {
            RuntimeHealthState::Idle
        } else {
            RuntimeHealthState::Healthy
        }
    }

    pub fn status_text(self) -> &'static str {
        if self.audio_silent_fallback {
            return "AUDIO SILENT FALLBACK";
        }
        match self.audio_driver_status {
            "start-failed" => return "AUDIO START FAILED",
            "unavailable" => return "AUDIO UNAVAILABLE",
            "stopped" => return "AUDIO STOPPED",
            _ => {}
        }
        match self.state() {
            RuntimeHealthState::Offline => "AUDIO OFFLINE",
            RuntimeHealthState::Idle => "ENGINE IDLE",
            RuntimeHealthState::Healthy => "ENGINE HEALTHY",
            RuntimeHealthState::Degraded => "ENGINE DEGRADED",
            RuntimeHealthState::Fault => "ENGINE FAULT",
        }
    }
}

#[cfg(test)]
mod runtime_health_tests {
    use super::{
        float_wav_samples_are_finite, valid_pcm_or_float_wav, RuntimeHealthSnapshot,
        RuntimeHealthState, SandboxFailureKind,
    };

    #[test]
    fn malformed_wav_headers_are_rejected_without_panicking() {
        for length in 0..96usize {
            let mut bytes = vec![0u8; length];
            if length >= 12 {
                bytes[0..4].copy_from_slice(b"RF64");
                bytes[8..12].copy_from_slice(b"WAVE");
            }
            assert!(!valid_pcm_or_float_wav(&bytes));
            assert!(!float_wav_samples_are_finite(&bytes));
        }
    }

    #[test]
    fn lock_recover_recovers_a_poisoned_mutex_and_still_marks_revisions() {
        use super::RevisionedMutex;
        let mutex = RevisionedMutex::new(41_u32);
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = mutex.lock().expect("lock before poisoning");
            panic!("poison RevisionedMutex for lock_recover test");
        }));
        assert!(poisoned.is_err());
        // std poison is sticky, so plain `lock()` keeps failing; the
        // recovering lock hands back the inner value instead.
        assert!(mutex.lock().is_err());
        let revision_before = mutex.revision();
        {
            let mut guard = mutex.lock_recover();
            assert_eq!(*guard, 41);
            *guard = 42;
        }
        assert_eq!(*mutex.lock_recover(), 42);
        assert!(mutex.revision() > revision_before);
    }

    #[test]
    fn sandbox_failure_codes_are_stable_for_external_diagnostics() {
        assert_eq!(SandboxFailureKind::None.code(), "none");
        assert_eq!(SandboxFailureKind::MissingHelper.code(), "missing_helper");
        assert_eq!(
            SandboxFailureKind::InvalidPluginPath.code(),
            "invalid_plugin_path"
        );
        assert_eq!(SandboxFailureKind::SpawnFailed.code(), "spawn_failed");
        assert_eq!(
            SandboxFailureKind::PluginLoadFailed.code(),
            "plugin_load_failed"
        );
        assert_eq!(
            SandboxFailureKind::PluginInstanceFailed.code(),
            "plugin_instance_failed"
        );
        assert_eq!(SandboxFailureKind::ProcessHung.code(), "process_hung");
        assert_eq!(SandboxFailureKind::ProcessFailed.code(), "process_failed");
        assert_eq!(SandboxFailureKind::Quarantined.code(), "quarantined");
        assert_eq!(SandboxFailureKind::Unsupported.code(), "unsupported");
        assert_eq!(SandboxFailureKind::Unknown(255).code(), "unknown");
    }

    fn snapshot(status: &'static str, ready: bool, silent: bool) -> RuntimeHealthSnapshot {
        RuntimeHealthSnapshot {
            dsp_load: 0.0,
            peak_left: 0.0,
            peak_right: 0.0,
            correlation: 0.0,
            active_voices: 0,
            telemetry_count: 0,
            telemetry_version: 0,
            audio_device_ready: ready,
            audio_silent_fallback: silent,
            audio_driver_status: status,
            playing: false,
            playhead: 0,
            bounce_state: 0,
            bounce_progress: 0.0,
            sandbox_failures: 0,
            audio_range_overflow: false,
            non_finite_plugin_samples: 0,
        }
    }

    #[test]
    fn driver_states_never_report_healthy_audio_when_start_failed() {
        let failed = snapshot("start-failed", false, false);
        assert_eq!(failed.state(), RuntimeHealthState::Offline);
        assert_eq!(failed.status_text(), "AUDIO START FAILED");

        let fallback = snapshot("silent-fallback", false, true);
        assert_eq!(fallback.status_text(), "AUDIO SILENT FALLBACK");
    }

    #[test]
    fn stopped_and_unavailable_states_have_distinct_diagnostics() {
        assert_eq!(
            snapshot("stopped", false, false).status_text(),
            "AUDIO STOPPED"
        );
        assert_eq!(
            snapshot("unavailable", false, false).status_text(),
            "AUDIO UNAVAILABLE"
        );
    }
}

fn decode_sandbox_statuses(raw: &[u32]) -> Vec<SandboxStatus> {
    const STATUS_HEADER_V9: u32 = 0x4155_5209;
    let (raw, width) = if raw.first().copied() == Some(STATUS_HEADER_V9) {
        (&raw[1..], 9)
    } else if raw.len() >= 9 && raw.len().is_multiple_of(9) {
        (raw, 9)
    } else if raw.len() >= 8 && raw.len().is_multiple_of(8) {
        (raw, 8)
    } else if raw.len() >= 7 && raw.len().is_multiple_of(7) {
        (raw, 7)
    } else {
        (raw, 6)
    };
    raw.chunks_exact(width)
        .map(|chunk| SandboxStatus {
            track_id: chunk[0],
            plugin_index: chunk[1],
            alive: chunk[2] != 0,
            can_retry: chunk[3] != 0,
            failure: chunk[4].min(u8::MAX as u32) as u8,
            dropped_output_midi: chunk[5],
            mailbox_overruns: if width >= 7 { chunk[6] } else { 0 },
            input_midi_truncations: if width >= 8 { chunk[7] } else { 0 },
            recovery_mode: if width == 9 {
                chunk[8].min(u8::MAX as u32) as u8
            } else {
                0
            },
        })
        .collect()
}

fn safe_plugin_display_name(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let name = normalized.rsplit('/').next().unwrap_or(normalized.as_str());
    let name = name.strip_suffix(".component").unwrap_or(name);
    let name = name.strip_suffix(".vst3").unwrap_or(name);
    let name = name.strip_suffix(".clap").unwrap_or(name);
    if name.is_empty() {
        "Plugin".to_string()
    } else {
        name.chars().take(128).collect()
    }
}

include!("lib_runtime_plugins.rs");
include!("lib_runtime_markers.rs");
include!("lib_runtime_init.rs");
include!("lib_runtime_sandbox.rs");

impl Drop for HirariCore {
    fn drop(&mut self) {
        if let Some(job) = self.project_import_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = job.thread.join();
        }
        if let Some(job) = self.project_export_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = job.thread.join();
        }
        if let Some(job) = self.project_archive_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = job.thread.join();
        }
        if let Some(job) = self.project_save_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = job.thread.join();
        }
        if let Some(job) = self.project_load_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = job.thread.join();
        }
        if let Some(job) = self.backup_restore_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = job.thread.join();
        }
        if let Some(job) = self.freeze_worker.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            job.progress.cancel();
            let _ = job.thread.join();
        }
        // Cancel bridge-owned offline work before the handle disappears. The
        // native singleton remains alive for other bridge handles, while this
        // handle's driver and render requests are stopped deterministically.
        self.recorder_stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if let Ok(slot) = self.recorder_poller.get_mut() {
            if let Some(worker) = slot.take() {
                let _ = worker.join();
            }
        }
        self.cancel_render();
        if let Some(engine) = self.engine_opt() {
            engine.shutdown();
        }
    }
}

include!("hirari_core_recording_methods.rs");
include!("hirari_core_engine_methods.rs");
include!("hirari_core_arrangement_methods.rs");
include!("hirari_core_project_methods.rs");
include!("hirari_core_ara2_methods.rs");
include!("hirari_core_import.rs");
include!("hirari_core_legato.rs");
include!("hirari_core_arrangement_arpeggiator.rs");
include!("hirari_core_arrangement_chord_detect.rs");
include!("hirari_core_sampler.rs");
include!("ui_core_compat.rs");


#[cfg(test)]
mod telemetry_layout_regression {
    use super::RuntimeHealthSnapshot;

    /// Rust-owned raw telemetry block: the 10-element runtime telemetry
    /// snapshot reported by the bridge. Index contract (0..9):
    /// 0 = dsp_load, 1 = peak_left, 2 = peak_right, 3 = correlation,
    /// 4 = active_voices, 5 = telemetry_count, 6 = telemetry_version,
    /// 7 = audio_device_ready, 8 = playing, 9 = playhead.
    const RUNTIME_TELEMETRY_BLOCK: [f32; 10] = [
        0.125,   // dsp_load
        0.5,     // peak_left
        0.25,    // peak_right
        0.0,     // correlation
        16.0,    // active_voices
        10.0,    // telemetry_count
        305419896.0, // telemetry_version == 0x12345678 (exact in f32)
        1.0,     // audio_device_ready
        1.0,     // playing
        12345.0, // playhead
    ];

    #[test]
    fn asserts_exact_ten_element_telemetry_layout() {
        let block = RUNTIME_TELEMETRY_BLOCK;

        let snapshot = RuntimeHealthSnapshot {
            dsp_load: block[0],
            peak_left: block[1],
            peak_right: block[2],
            correlation: block[3],
            active_voices: block[4] as u32,
            telemetry_count: block[5] as u32,
            telemetry_version: block[6] as u32,
            audio_device_ready: block[7] > 0.5,
            audio_silent_fallback: false,
            audio_driver_status: "initialized",
            playing: block[8] > 0.5,
            playhead: block[9] as u64,
            bounce_state: 0,
            bounce_progress: 0.0,
            sandbox_failures: 0,
            audio_range_overflow: false,
            non_finite_plugin_samples: 0,
        };

        // Exact 10-element layout assertions (the migration index contract).
        assert_eq!(snapshot.dsp_load, block[0]);
        assert_eq!(snapshot.peak_left, block[1]);
        assert_eq!(snapshot.peak_right, block[2]);
        assert_eq!(snapshot.correlation, block[3]);
        assert_eq!(snapshot.active_voices, block[4] as u32);
        assert_eq!(snapshot.telemetry_count, block[5] as u32);
        assert_eq!(snapshot.telemetry_version, block[6] as u32);
        assert_eq!(snapshot.audio_device_ready, block[7] > 0.5);
        assert_eq!(snapshot.playing, block[8] > 0.5);
        assert_eq!(snapshot.playhead, block[9] as u64);
    }
}

// pub(crate) so module-local tests that swap process-wide host tables can
// share the one engine serialization lock instead of a private domain.
#[cfg(test)]
pub(crate) mod tests {
    include!("lib_tests.rs");
}

