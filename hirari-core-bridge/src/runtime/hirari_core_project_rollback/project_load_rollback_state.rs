// Full in-memory rollback for project hydration. The native binary snapshot is
// only one layer: several project-scoped stores deliberately live outside it.

pub(crate) struct ProjectLoadRollbackState {
    document: crate::project::ProjectDocument,
    native_snapshot: PathBuf,
    native_midi: Vec<u64>,
    midi_notes: Vec<crate::project_contracts::MidiNoteContract>,
    midi_rates: HashMap<(u32, u32, u8, u64), u16>,
    midi_transaction_before: Option<(
        u32,
        Vec<crate::project_contracts::MidiNoteContract>,
        HashMap<(u32, u32, u8, u64), u16>,
    )>,
    midi_lyric_history: Vec<MidiLyricHistoryEntry>,
    undo: crate::undo_transaction::UndoHistorySnapshot,
    comping: crate::comping::CompingOrchestrator,
    comping_history: Vec<CompingHistoryEntry>,
    comping_redo_history: Vec<CompingHistoryEntry>,
    chord_history: Vec<ChordHistoryEntry>,
    chord_redo_history: Vec<ChordHistoryEntry>,
    marker_history: Vec<MarkerHistoryEntry>,
    marker_redo_history: Vec<MarkerHistoryEntry>,
    key_event_history: Vec<KeyEventHistoryEntry>,
    key_event_redo_history: Vec<KeyEventHistoryEntry>,
    repeat_section_history: Vec<RepeatSectionHistoryEntry>,
    repeat_section_redo_history: Vec<RepeatSectionHistoryEntry>,
    drum_lane_history: Vec<DrumLaneHistoryEntry>,
    drum_lane_redo_history: Vec<DrumLaneHistoryEntry>,
    track_stack_base_volumes: HashMap<u32, f32>,
    midi_pickup_acquired: std::collections::HashSet<String>,
    tonal_root: i32,
    tonal_scale: crate::tonal_sync::ScaleTypeRust,
    tonal_version: u32,
    playhead: u64,
    playing: bool,
    sample_rate: u32,
    block_size: u32,
    vca_groups: Vec<crate::project_contracts::VcaGroupContract>,
    macro_values: [f32; crate::macro_mapping::MAX_MACROS],
    midi_learn: crate::midi_learn::MidiLearnSnapshot,
    control_room_runtime: crate::control_room_runtime::ControlRoomRuntimeSnapshot,
    control_room: crate::control_room::ControlRoomState,
    /// Mixer snapshot rack, captured directly: hydration resets the store
    /// before repopulating it from the candidate document, so a failed load
    /// would otherwise lose the outgoing project's snapshots entirely.
    /// (`SnapshotOrchestrator` is not `Clone`; its snapshot vec is.)
    mix_snapshots: Vec<crate::snapshots::MixSnapshot>,
    /// Hitpoint mirror captured directly, bypassing the save-time filter
    /// `build_project_document_v2` applies to `document.hitpoints`: rows
    /// stranded by geometry edits are filtered out of the document but must
    /// come back verbatim on rollback so undo can restore their validity.
    hitpoints: Vec<crate::project_contracts::HitpointContract>,
    /// Clip controller mirror captured the same direct way, bypassing
    /// the save-time validity filter applied to
    /// `document.clip_controller_events`: stranded rows come back
    /// verbatim on rollback like hitpoints.
    clip_controller_events: Vec<crate::project_contracts::ClipControllerEventContract>,
    /// Aux-binding registry snapshot for the capturing engine, taken
    /// directly like hitpoints above: candidate hydration clears and
    /// re-registers bindings inside `restore_project_elements`, and
    /// failures after it returns (finalize) roll back through here, so
    /// the outgoing project's bindings must come back verbatim. The
    /// key is stored separately because an empty snapshot must still
    /// clear candidate registrations made under the same key.
    aux_engine_key: usize,
    aux_output_bindings: Vec<crate::project_contracts::AuxOutputBinding>,
}include!("capture_project_load_rollback.rs");
include!("restore_project_load_rollback.rs");


/// Opaque full-project rollback capture for host-driven multi-step
/// operations that mutate the project outside the loaders (template
/// starters): snapshot the outgoing project (native snapshot + every
/// Rust mirror the load rollback restores), run the operation, and
/// restore verbatim on failure via `restore_project_rollback`.
/// Restoring also bumps the load generation (editors re-attach
/// through the normal publish reset) and deletes the temp native
/// snapshot file.
pub struct ProjectRollbackCapture {
    state: ProjectLoadRollbackState,
}

impl HirariCore {
    /// Captures the current project for a later
    /// `restore_project_rollback`. `None` when no engine is attached
    /// or the capture itself fails (poisoned mirror lock, snapshot
    /// write failure — logged; callers proceed unprotected only if
    /// they choose to).
    pub fn capture_project_rollback(&self) -> Option<ProjectRollbackCapture> {
        let engine = self.engine_opt()?;
        let path = std::env::temp_dir().join(format!(
            "hirari-starter-rollback-{}-{}.native",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        match self.capture_project_load_rollback(engine, path) {
            Ok(state) => Some(ProjectRollbackCapture { state }),
            Err(error) => {
                log::warn!("project rollback capture failed: {error}");
                None
            }
        }
    }

    /// Restores a capture taken by `capture_project_rollback`,
    /// discarding everything the project became since. `true` iff
    /// the full rollback landed (native snapshot, mirrors, and
    /// histories); on failure the temp snapshot is left in place
    /// for diagnosis and the project may be partially restored —
    /// callers must surface the failure, not claim success.
    pub fn restore_project_rollback(&self, capture: &ProjectRollbackCapture) -> bool {
        match self.restore_project_load_rollback(&capture.state) {
            Ok(()) => true,
            Err(error) => {
                log::warn!("project rollback restore failed: {error}");
                false
            }
        }
    }
}
