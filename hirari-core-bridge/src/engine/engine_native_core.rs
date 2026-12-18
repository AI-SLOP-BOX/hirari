//! The unified engine type and its host ops entry points, split out of
//! engine_native.rs.
use super::*;

pub struct HirariUnifiedEngine {
    tracks_mutex: Box<Mutex<()>>,
    /// Prevents format changes from reallocating buffers during freeze DSP.
    pub(crate) freeze_format: Mutex<()>,
    pub(crate) freeze_history_rejected: std::sync::atomic::AtomicBool,
    session: *mut c_void,
}

impl HirariUnifiedEngine {
    /// Builds the engine: one Rust graph lock, the session bag bound to this
    /// engine's address, and the sandbox recovery loop. The bag built and
    /// bound every store, including the block, before this returns; only the
    /// recovery loop needs the engine's own address to key by.
    pub(crate) fn new() -> Box<Self> {
        install_native_host_tables();
        let mut engine = Box::new(HirariUnifiedEngine {
            tracks_mutex: Box::default(),
            freeze_format: Mutex::default(),
            freeze_history_rejected: Default::default(),
            session: ptr::null_mut(),
        });
        // SAFETY: `engine`'s address is stable inside its box and the mutex
        // box outlives the session, so the bag can borrow both addresses.
        let session = {
            crate::engine_session::hirari_engine_session_create(
                &*engine as *const HirariUnifiedEngine as *mut c_void,
                &*engine.tracks_mutex as *const Mutex<()> as *mut c_void,
            )
        };
        engine.session = session;
        let midi = engine.handle(H_MIDI_SNAPSHOT_STORE).cast::<crate::midi_note_edit::MidiSnapshotStore>();
        if let Some(store) = unsafe { midi.as_ref() } {
            store.bind_engine(engine.host());
        }
        unsafe {
            crate::sandbox_recovery_runtime::hirari_sandbox_recovery_start(
                engine.host(),
                engine.handle(H_FORENSIC_JOURNAL),
            );
        }
        engine
    }

    pub(crate) fn handle(&self, kind: u32) -> *mut c_void {
        handle_of_host(self as *const Self as *const c_void, kind)
    }

    pub(crate) fn block(&self) -> *mut c_void {
        self.handle(H_ENGINE_BLOCK)
    }

    pub(crate) fn track_table(&self) -> *mut c_void {
        self.handle(H_TRACK_TABLE)
    }

    pub(crate) fn host(&self) -> *mut c_void {
        self as *const Self as *mut c_void
    }

    /// Locks the graph for one control-plane walk. The lock is not recursive,
    /// so a call that takes it itself — the graph resync — runs once this
    /// guard drops.
    pub(crate) fn lock_tracks(&self) -> parking_lot::MutexGuard<'_, ()> {
        self.tracks_mutex.lock()
    }

    /// The track in the live graph, resolved under the graph lock.
    pub(crate) fn find_track_locked(&self, tid: u32) -> *mut c_void {
        unsafe { crate::engine_track_table::hirari_engine_track_find(self.track_table(), tid) }
    }

    pub(crate) fn invalidate_midi_freezes(&self, tracks: &[u32]) {
        let _lock = self.lock_tracks();
        let mut invalidated = false;
        for &id in tracks {
            let track = self.find_track_locked(id);
            let frozen = unsafe { crate::engine_track::hirari_track_storage(
                track, crate::engine_track::STORAGE_FROZEN,
            ) };
            if unsafe { crate::track_frozen_store::hirari_track_frozen_store_is_frozen(frozen) } {
                unsafe { crate::engine_track::hirari_track_begin_edit(track) };
                invalidated = true;
            }
        }
        if invalidated {
            // The device may already have staged the new events against the
            // old freeze. Reconcile sustained notes on the next live block.
            crate::engine_block_host::request_live_midi_reconciliation(self.block());
        }
    }

    /// Copies the metadata of the published graph under the graph lock.
    /// The raw pointers may expire on the next publication.
    pub fn published_tracks(&self) -> crate::engine_track_table::HirariTrackSnapshot {
        let _lock = self.lock_tracks();
        let mut published = crate::engine_track_table::HirariTrackSnapshot::default();
        unsafe {
            crate::engine_track_table::hirari_engine_track_snapshot(self.track_table(), &mut published)
        };
        published
    }

    /// A copy of the track that outlives the topology lock: an operation that
    /// can block on a worker or vendor UI code holds this and releases it when
    /// done.
    pub(crate) fn take_track_owner(&self, tid: u32) -> *mut c_void {
        let _lock = self.lock_tracks();
        unsafe { crate::engine_track_table::hirari_engine_track_retain(self.track_table(), tid) }
    }

    /// Republishes the track snapshot under the caller's graph lock.
    pub(crate) fn publish_track_snapshot_locked(&self, stamp_audio_generation: bool) {
        let block = self.block();
        unsafe {
            crate::engine_track_table::hirari_engine_track_publish(
                self.track_table(),
                crate::engine_block_host::hirari_engine_block_generation(block),
                stamp_audio_generation,
            );
        }
    }

    pub(crate) fn published_tracks_live_locked(&self) -> Vec<*mut c_void> {
        let table = self.track_table();
        unsafe {
            let count = crate::engine_track_table::hirari_engine_track_count(table);
            let pointers = crate::engine_track_table::hirari_engine_track_ptrs(table);
            if pointers.is_null() {
                return Vec::new();
            }
            std::slice::from_raw_parts(pointers, count).to_vec()
        }
    }

    /// Stops the graph and tears down the live session. Idempotent.
    pub fn shutdown(&self) {
        let block = self.block();
        let was_shutdown = unsafe {
            crate::engine_block_host::hirari_engine_block_take_shutdown(block) != 0
        };
        unsafe {
            crate::engine_block_host::hirari_engine_block_set_playing(block, 0);
            crate::engine_block_host::hirari_engine_block_join_callbacks(block);
            // Shutdown must cancel offline work before joining it. Joining a
            // render that is still publishing blocks can otherwise keep app
            // teardown alive indefinitely.
            crate::bounce_driver::hirari_bounce_join(self.handle(H_BOUNCE_SESSION));
        }
        crate::sandbox_recovery_runtime::hirari_sandbox_recovery_stop();
        if was_shutdown {
            return;
        }
        let _lock = self.lock_tracks();
        // Retiring the table releases every track handle, live and deferred,
        // so a callback that has already been joined cannot be holding a
        // dangling track pointer.
        crate::engine_session::hirari_engine_session_close_graph(self.session);
        self.mark_project_layout_changed();
    }

    /// Starts a fresh project: resets every project-scoped store and
    /// bootstraps one audio track so the canvas is immediately usable.
    pub fn new_project(&self) {
        let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
        self.new_project_with_midi_reset_under_gate(&gate, || {
            unsafe {
                crate::midi_note_edit::hirari_midi_notes_reset_project_state_locked(
                    self.handle(H_MIDI_SNAPSHOT_STORE),
                    ptr::null(),
                    0,
                    self.handle(H_UNDO),
                    &gate,
                )
            }
        });
    }

    /// Project reset with the MIDI edit gate already held. Authoring locks must
    /// be acquired before this gate; keeping both for the whole native reset
    /// closes the window where realtime notes and their metadata could describe
    /// different projects.
    pub(crate) fn new_project_with_midi_reset_under_gate(
        &self,
        _gate: &crate::midi_note_edit::MidiEditGateGuard,
        reset_midi: impl FnOnce() -> bool,
    ) {
        self.set_playing(false);
        let block = self.block();
        unsafe {
            crate::engine_block_host::hirari_engine_block_join_callbacks(block);
            // Input monitoring is a live device assignment, not project data.
            // Clear it before reusing any track IDs in the new project.
            crate::engine_input_block::hirari_input_blocks_reset(self.handle(H_INPUT_BLOCKS));
            crate::engine_rings::hirari_engine_command_ring_clear(
                self.handle(H_ENGINE_RINGS).cast(),
            );
            crate::region_jobs::hirari_region_jobs_clear(self.host());
            crate::engine_block_host::hirari_engine_block_set_test_tone(block, 0);
            crate::engine_block_host::hirari_engine_block_set_playhead(block, 0);
            crate::midi_orchestration::hirari_mpe_state_reset(self.handle(H_MPE_STATE).cast());
            crate::mpe_manager::hirari_mpe_manager_reset(self.handle(H_MPE_MANAGER));
            // History and scheduled notes are both project-scoped. The callback
            // owns the edit gate so Core can replace its authoring mirrors in
            // the same uninterrupted critical section.
            if !reset_midi() {
                log_post(1, 0x2102, "MIDI_PROJECT_RESET_FAILED");
            }
            // Macro targets and lock-free MIDI-learn mappings are project
            // state too. Leaving either store alive lets controller traffic
            // from the previous document mutate the newly opened project.
            crate::macro_mapping::hirari_macro_control_reset(self.handle(H_MACRO_CONTROL));
            crate::midi_learn::hirari_midi_learn_reset(self.handle(H_MIDI_LEARN));
            crate::native_pdc::hirari_native_pdc_reset_for_project(self.handle(H_PDC));
            crate::sidechain_manager::hirari_sidechain_engine_reset(
                self.handle(H_SIDECHAIN_ENGINE),
            );
            crate::routing_engine_core::hirari_routing_engine_reset(self.handle(H_ROUTING));
            crate::bus_audio::hirari_bus_system_reset(self.handle(H_BUS_SYSTEM));
            crate::control_room_runtime::hirari_control_room_reset(self.handle(H_CONTROL_ROOM));
            crate::tempo::hirari_tempo_map_set_current_bpm(self.handle(H_TEMPO), 120.0);
            crate::engine_block_host::hirari_engine_block_set_master_gain(block, 1.0);
            // Region ids restart with the project, so cached peaks must not
            // survive.
            crate::region_audio::hirari_region_waveform_clear(self.host());
        }
        let _lock = self.lock_tracks();
        unsafe {
            crate::sidechain_route_store::hirari_sidechain_routes_clear(
                self.handle(H_SIDECHAIN_ROUTES),
            );
            // Keep the previous graph alive through publication of the new one.
            crate::engine_track_table::hirari_engine_track_defer_all(self.track_table());
        }
        self.mark_project_layout_changed();
        unsafe { crate::id_host::hirari_ids_reset_project(self.host()) };
        // Start with one audio track so a new project is immediately usable
        // for importing or recording, instead of presenting a dead empty
        // canvas.
        unsafe {
            let mut bootstrap: *mut c_void = ptr::null_mut();
            let bootstrap_owner = crate::engine_track::hirari_track_new(
                1,
                b"Audio 1".as_ptr(),
                7,
                0, // Track kind audio.
                crate::engine_block_host::hirari_engine_block_layout_revision(block),
                &mut bootstrap,
            );
            if !bootstrap_owner.is_null() {
                let _ = crate::engine_block_host::hirari_engine_block_prepare_track(
                    block,
                    bootstrap,
                );
                let _ = crate::engine_track_table::hirari_engine_track_insert(
                    self.track_table(),
                    0,
                    bootstrap_owner,
                );
                self.mark_project_layout_changed();
            }
        }
        self.publish_track_snapshot_locked(true);
        drop(_lock);
        crate::engine_transport::stop_at_host(self.host());
    }

    /// Imports one region under the given track; the import policy and the
    /// worker live in Rust (`region_jobs.rs`) and this only translates the
    /// result codes into the UI diagnostics.
    pub fn add_region(&self, tid: u32, path: &str, start_sample: f64) -> bool {
        let result = unsafe {
            crate::region_jobs::hirari_region_import_add(
                self.host(),
                tid,
                path.as_ptr(),
                path.len(),
                start_sample,
            )
        };
        if result == 1 {
            log_post(1, 0x2102, "REGION_TRACK_NOT_FOUND");
        } else if result == 2 {
            log_post(1, 0x2101, "REGION_IMPORT_FAILED");
        }
        result == 0
    }

    pub fn set_plugin_bypass(&self, tid: u32, plugin_index: u32, bypassed: bool) -> bool {
        if !unsafe {
            crate::plugin_edit_host::hirari_plugin_edit_set_bypass(
                self.host(),
                tid,
                plugin_index,
                bypassed,
            )
        } {
            return false;
        }
        // Bypass changes alter the active latency path. Rebuild the published
        // routing/PDC state now that the edit host has released the graph
        // lock.
        self.sync_structural_changes();
        true
    }

    pub fn has_sidechain_link(&self, source_id: u32, dest_id: u32, plugin_index: u32) -> bool {
        unsafe {
            crate::sidechain_manager::hirari_sidechain_engine_has_link(
                self.handle(H_SIDECHAIN_ENGINE),
                dest_id,
                plugin_index,
                source_id,
            )
        }
    }

    /// Appends one processing step to a region's history.
    pub fn append_region_processing(
        &self,
        tid: u32,
        rid: u32,
        step_id: u32,
        operation: &str,
        parameter: f32,
        enabled: bool,
    ) -> bool {
        let Some(session) = crate::track_session::TrackSession::open(self.host(), tid) else {
            return false;
        };
        let step = crate::region_processing_history::HirariEventStep {
            id: step_id,
            operation: operation.as_ptr(),
            operation_len: operation.len(),
            parameter,
            enabled,
        };
        unsafe {
            crate::region_store::hirari_region_store_append_processing(session.track(), rid, step)
        }
    }

    /// Clears a region's processing history.
    pub fn clear_region_processing(&self, tid: u32, rid: u32) -> bool {
        crate::track_session::TrackSession::open(self.host(), tid).is_some_and(|session| {
            crate::region_store::hirari_region_store_clear_processing(session.track(), rid)
        })
    }

    /// The project's rendered waveform peaks for one region.
    pub fn get_region_waveform(&self, tid: u32, rid: u32, num_peaks: u32) -> Vec<f32> {
        let buffer =
            unsafe { crate::region_audio::hirari_region_waveform(self.host(), tid, rid, num_peaks) };
        let mut samples = Vec::new();
        unsafe {
            if !buffer.is_null() {
                let data = crate::region_audio::hirari_float_buffer_data(buffer);
                let count = crate::region_audio::hirari_float_buffer_len(buffer);
                if !data.is_null() && count != 0 {
                    samples.reserve(count);
                    samples.extend_from_slice(std::slice::from_raw_parts(data, count));
                }
                crate::region_audio::hirari_float_buffer_destroy(buffer);
            }
        }
        samples
    }

    /// Runs one synchronous bounce after rebuilding the published snapshot, so
    /// a bounce can never observe an empty or stale track graph.
    pub fn bounce_project(&self, path: &str, format: u32) -> bool {
        unsafe {
            crate::bounce_driver::hirari_bounce_render_driver(
                self.host(),
                self.handle(H_BOUNCE_SESSION),
                bounce_ops(),
                path.as_ptr(),
                path.len(),
                format,
            )
        }
    }

    /// Renders exactly one sample range [start, end) to a WAV file.
    pub fn bounce_project_range(
        &self,
        path: &str,
        format: u32,
        start_sample: u64,
        end_sample: u64,
    ) -> bool {
        let path_ok = path
            .rfind('.')
            .is_some_and(|dot| path[dot..].eq_ignore_ascii_case(".wav"));
        if !path_ok || end_sample <= start_sample {
            return false;
        }
        unsafe {
            crate::bounce_driver::render_bounce_request(
                self.host(),
                self.handle(H_BOUNCE_SESSION),
                bounce_ops(),
                path.as_ptr(),
                path.len(),
                format,
                Some(start_sample..end_sample),
                None,
                false,
            )
        }
    }

    pub(crate) fn bounce_stem(
        &self,
        path: &str,
        format: u32,
        stem: crate::bounce_driver::StemRenderOptions,
        asynchronous: bool,
    ) -> bool {
        if crate::layout_gather::with_track_storage(self.host().cast_const(), stem.track_id, 0, |_| ())
            .is_none()
        {
            return false;
        }
        crate::bounce_driver::render_stem(
            self.handle(H_BOUNCE_SESSION),
            self.host(),
            bounce_ops(),
            path,
            format,
            stem,
            asynchronous,
        )
    }

    /// Starts one bounce on the offline worker.
    pub fn bounce_project_async(&self, path: &str, format: u32) -> bool {
        unsafe {
            crate::bounce_driver::hirari_bounce_start_async(
                self.handle(H_BOUNCE_SESSION),
                self.host(),
                bounce_ops(),
                path.as_ptr(),
                path.len(),
                format,
            )
        }
    }

    pub(crate) fn queue_project_export(
        &self,
        path: &str,
        format: u32,
        range: Option<std::ops::Range<u64>>,
        tail_millis: u32,
    ) -> bool {
        crate::bounce_driver::queue_project_export(
            self.handle(H_BOUNCE_SESSION), self.host(), bounce_ops(), path, format, range, tail_millis,
        )
    }

    pub(crate) fn bounce_failure(&self) -> Option<&'static str> {
        crate::bounce_driver::bounce_failure(self.handle(H_BOUNCE_SESSION))
    }

    pub fn get_bounce_progress(&self) -> f32 {
        crate::bounce_driver::hirari_bounce_progress(self.handle(H_BOUNCE_SESSION))
    }

    pub fn get_bounce_state(&self) -> u32 {
        crate::bounce_driver::hirari_bounce_state(self.handle(H_BOUNCE_SESSION))
    }

    pub fn cancel_bounce(&self) -> bool {
        crate::bounce_driver::hirari_bounce_cancel(self.handle(H_BOUNCE_SESSION))
    }

    pub fn pause_bounce(&self) -> bool {
        crate::bounce_driver::hirari_bounce_pause(self.handle(H_BOUNCE_SESSION))
    }

    pub fn resume_bounce(&self) -> bool {
        crate::bounce_driver::hirari_bounce_resume(self.handle(H_BOUNCE_SESSION))
    }

    /// Sets the project tonality.
    ///
    /// Admits exactly the shared project ranges: root pitch class
    /// `0..=11` and a scale type `ScaleTypeRust::from_index` maps
    /// (`0..=10`). Callers treat a `false` return as refusal — the load
    /// path and the key-signature rollback both rely on it — so an
    /// out-of-range pair leaves the stored pair untouched instead of
    /// being written back into a saved document the loader refuses.
    pub fn set_project_scale(&self, root: i32, scale_type: i32) -> bool {
        if !(0..=11).contains(&root)
            || u32::try_from(scale_type)
                .ok()
                .and_then(|index| crate::tonal_sync::ScaleTypeRust::from_index(index))
                .is_none()
        {
            return false;
        }
        unsafe {
            crate::engine_block_host::hirari_engine_block_set_project_scale(
                self.block(),
                root,
                scale_type,
            );
        }
        true
    }

    pub fn set_articulation_map(&self, track_id: u32, _map_hash: u32) -> bool {
        crate::track_session::TrackSession::open(self.host(), track_id).is_some()
    }

    /// The AI arrangement pass: project extent and section analysis are
    /// Rust-owned; the engine keeps the event queue behind the marker sink.
    pub fn execute_auto_arrangement(&self) -> bool {
        let mut harmony_tension = 0.5f32;
        let mut harmony_valence = 0.5f32;
        unsafe {
            crate::harmonic_context::hirari_harmonic_context_get(
                &mut harmony_tension,
                &mut harmony_valence,
                ptr::null_mut(),
            );
            crate::auto_arrangement::hirari_engine_auto_arrange(
                self.host(),
                crate::tempo::hirari_tempo_map_get_current_bpm(self.handle(H_TEMPO)),
                crate::engine_block_host::hirari_engine_block_device_sample_rate(self.block()),
                harmony_tension,
                harmony_valence,
                Some(emit_structure_marker),
            )
        }
    }

    /// Tempo edit entry point kept for the native contract tests that drive
    /// the engine directly; every other tempo edit reaches Rust without
    /// crossing this facade.
    pub fn set_tempo(&self, bpm: f32) -> bool {
        let block = self.block();
        unsafe {
            crate::hirari_tempo_edit_set_tempo(
                self.handle(H_TEMPO),
                self.handle(H_UNDO),
                crate::log_buffer::hirari_log_buffer_default_state(),
                crate::engine_block_host::hirari_engine_block_playhead(block),
                crate::engine_block_host::hirari_engine_block_device_sample_rate(block),
                bpm,
            )
        }
    }

    /// Storage only: the bridge owns the range check and the undo entry.
    pub fn set_master_gain(&self, value: f32) -> bool {
        unsafe {
            crate::engine_block_host::hirari_engine_block_set_master_gain(self.block(), value);
        }
        true
    }

    pub fn get_master_gain(&self) -> f32 {
        unsafe { crate::engine_block_host::hirari_engine_block_master_gain(self.block()) }
    }

    pub fn get_sample_rate(&self) -> f64 {
        unsafe {
            crate::engine_block_host::hirari_engine_block_device_sample_rate(self.block())
        }
    }

    pub fn bus_track_exists(&self, bus_track_id: u32) -> bool {
        if bus_track_id == 0 {
            return false;
        }
        let _lock = self.lock_tracks();
        let track = self.find_track_locked(bus_track_id);
        !track.is_null()
            && unsafe { crate::engine_track::hirari_track_type(track) } == TRACK_TYPE_BUS
    }

    pub(crate) fn midi_track_exists(&self, track_id: u32) -> bool {
        matches!(self.track_type_for_id(track_id),
            Some(crate::engine_track::TRACK_TYPE_MIDI | crate::engine_track::TRACK_TYPE_INSTRUMENT))
    }

    pub(crate) fn track_type_for_id(&self, track_id: u32) -> Option<u32> {
        let _lock = self.lock_tracks();
        let track = self.find_track_locked(track_id);
        (!track.is_null()).then(|| unsafe { crate::engine_track::hirari_track_type(track) })
    }

    pub fn mark_project_state_changed(&self) {
        unsafe {
            crate::engine_block_host::hirari_engine_block_mark_control(self.block());
        }
    }

    pub fn midi_clock_tick(&self, timestamp: u64) {
        unsafe {
            crate::external_sync_runtime::hirari_external_sync_tick(
                self.handle(H_EXTERNAL_SYNC),
                timestamp,
            );
        }
    }

    pub fn midi_clock_ticks(&self) -> u64 {
        unsafe {
            crate::external_sync_runtime::hirari_external_sync_ticks(self.handle(H_EXTERNAL_SYNC))
        }
    }

    pub fn midi_clock_last_tick(&self) -> u64 {
        unsafe {
            crate::external_sync_runtime::hirari_external_sync_last_tick(
                self.handle(H_EXTERNAL_SYNC),
            )
        }
    }

    pub fn midi_clock_rate(&self) -> f64 {
        unsafe {
            crate::external_sync_runtime::hirari_external_sync_rate(self.handle(H_EXTERNAL_SYNC))
        }
    }

    pub fn set_midi_clock_rate(&self, bpm: f64) {
        unsafe {
            crate::external_sync_runtime::hirari_external_sync_set_rate(
                self.handle(H_EXTERNAL_SYNC),
                bpm,
            );
        }
    }

    pub fn midi_snapshot_store(&self) -> usize {
        self.handle(H_MIDI_SNAPSHOT_STORE) as usize
    }

    pub fn midi_expression_store(&self) -> usize {
        self.handle(crate::engine_session::H_MIDI_EXPRESSION_STORE) as usize
    }

    pub fn midi_learn_state(&self) -> usize {
        self.handle(H_MIDI_LEARN) as usize
    }

    pub fn mpe_manager_state(&self) -> usize {
        self.handle(H_MPE_MANAGER) as usize
    }

    pub fn macro_control_state(&self) -> usize {
        self.handle(H_MACRO_CONTROL) as usize
    }

    pub fn preview_synth_state(&self) -> usize {
        self.handle(H_PREVIEW_SYNTH) as usize
    }

    pub fn pdc_state(&self) -> usize {
        self.handle(H_PDC) as usize
    }

    pub fn preview_sampler(&self) -> usize {
        self.handle(H_PREVIEW_SAMPLER) as usize
    }

    pub fn metronome_state(&self) -> usize {
        self.handle(H_METRONOME) as usize
    }

    pub fn routing_engine_state(&self) -> usize {
        self.handle(H_ROUTING) as usize
    }

    pub fn engine_block_state(&self) -> usize {
        self.block() as usize
    }

    pub fn meter_state(&self) -> usize {
        self.handle(H_METER) as usize
    }

    pub fn bounce_session_state(&self) -> usize {
        self.handle(H_BOUNCE_SESSION) as usize
    }

    pub fn join_audio_callbacks(&self) {
        unsafe {
            crate::engine_block_host::hirari_engine_block_join_callbacks(self.block());
        }
    }
}

impl Drop for HirariUnifiedEngine {
    fn drop(&mut self) {
        // Async region jobs hold the engine host pointer; join them before any
        // store they may still reach is destroyed. Scoped to this host so
        // other live engines keep their queued jobs (hirari#13).
        unsafe { crate::region_jobs::hirari_region_jobs_shutdown_for_host(self.host()) };
        // Rust keys cached peaks by engine address; a later engine may reuse it.
        unsafe { crate::region_audio::hirari_region_waveform_clear(self.host()) };
        self.shutdown();
        // Sandbox observed-health state is keyed by engine address for the
        // same reason. Drop it after shutdown() has joined the recovery thread.
        unsafe { crate::plugin_sandbox_maintenance::hirari_plugin_sandbox_maintenance_forget(self.host()) };
        // Aux bindings are keyed by this engine's block-state address;
        // a later engine may reuse it and inherit stale routing (and
        // the graph walk's aux fast path stays defeated) unless the
        // registry entry drops with the engine, like the other caches.
        crate::project_contracts::clear_aux_output_bindings_for_engine(self.engine_block_state());
        // The bag owns the teardown order: the block goes before the stores it
        // borrows and the journal stops before the state its writer reads.
        crate::engine_session::hirari_engine_session_destroy(self.session);
        self.session = ptr::null_mut();
    }
}

/// The graph resync the undo replay and plugin edit host call by address.
///
/// # Safety
/// `host` must be a live engine host.
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_sync_structural_changes(host: *mut c_void) {
    if !host.is_null() {
        unsafe { (*(host as *const HirariUnifiedEngine)).sync_structural_changes() };
    }
}

/// The FPU denormal guard. The enter/leave implementation is Rust
/// (`realtime_thread.rs`) and is a no-op where the FPU needs no help.
struct DenormalGuard(u64);

impl DenormalGuard {
    pub(crate) fn enter() -> Self {
        Self(crate::realtime_thread::hirari_denormal_control_enter())
    }
}

impl Drop for DenormalGuard {
    fn drop(&mut self) {
        crate::realtime_thread::hirari_denormal_control_leave(self.0);
    }
}

/// The engine's graph lock, driven by its address through the same ABI the
/// Rust edit-host sessions already use (`track_session.rs`). The mutex is the
/// engine's own, so the graph is guarded against every control-plane edit.
///
/// # Safety
/// `tracks_mutex` must be the address of the engine's `Mutex<()>`.
#[no_mangle]
pub unsafe extern "C" fn hirari_tracks_mutex_lock(tracks_mutex: *mut c_void) {
    if !tracks_mutex.is_null() {
        let mutex = unsafe { &*(tracks_mutex as *const Mutex<()>) };
        // The guard is intentionally leaked: the lock is released by the
        // matching `hirari_tracks_mutex_unlock` on the same thread, exactly as
        // the C++ `std::mutex::lock`/`unlock` pair behaved.
        std::mem::forget(mutex.lock());
    }
}

/// # Safety
/// `tracks_mutex` must be the address of the engine's `Mutex<()>` currently
/// locked by this thread.
#[no_mangle]
pub unsafe extern "C" fn hirari_tracks_mutex_unlock(tracks_mutex: *mut c_void) {
    if !tracks_mutex.is_null() {
        let mutex = unsafe { &*(tracks_mutex as *const Mutex<()>) };
        unsafe { mutex.force_unlock() };
    }
}

/// One section marker per detected arrangement section; the section length
/// travels as the event value.
unsafe extern "C" fn emit_structure_marker(context: *mut c_void, start: u64, length: u64) {
    let engine = unsafe { &*(context as *const HirariUnifiedEngine) };
    unsafe {
        crate::engine_rings::hirari_engine_event_ring_push(
            engine.handle(H_ENGINE_RINGS).cast(),
            start,
            0x50, // EVENT_TYPE_STRUCTURE_MARKER
            0,
            length as f32,
            ptr::null(),
            0,
        );
    }
    log_post(0, 0, "AI | ARRANGEMENT | SECTION_DETECTED");
}

#[path = "engine_native_sync.rs"]
mod sync_;

#[cfg(test)]
mod aux_binding_drop_tests {
    // Engine-drop home declared here (not track_runtime_contract.rs,
    // an FFI integration test that cannot see the pub(crate) registry):
    // dropping the owning core/engine must clear its aux bindings so a
    // recycled block-state address starts empty on the next engine.
    #[test]
    fn dropping_a_core_clears_its_aux_bindings_and_a_recreated_core_starts_empty() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let engine_key = core
            .engine_opt()
            .expect("engine must exist")
            .engine_block_state();
        assert_ne!(engine_key, 0);
        crate::project_contracts::clear_aux_output_bindings_for_engine(engine_key);
        let binding = crate::project_contracts::AuxOutputBinding {
            engine_key,
            source_track_id: 101,
            plugin_index: 0,
            source_bus_index: 1,
            destination_track_id: 102,
            gain: 1.0,
        };
        assert!(crate::project_contracts::register_aux_output_binding(binding));
        assert_eq!(
            crate::project_contracts::aux_output_bindings_for_engine(engine_key),
            vec![binding]
        );

        drop(core);
        assert!(
            crate::project_contracts::aux_output_bindings_for_engine(engine_key).is_empty(),
            "engine drop must clear its aux bindings"
        );

        let recreated = crate::HirariCore::new_offline().expect("recreated core must initialize");
        let recreated_key = recreated
            .engine_opt()
            .expect("engine must exist")
            .engine_block_state();
        assert_ne!(recreated_key, 0);
        assert!(
            crate::project_contracts::aux_output_bindings_for_engine(recreated_key).is_empty(),
            "a recreated engine must not inherit bindings from a recycled address"
        );
    }
}

#[cfg(test)]
mod project_scale_gate_tests {
    #[test]
    fn set_project_scale_refuses_pairs_outside_the_shared_project_ranges() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let engine = core.engine_opt().expect("engine must exist");
        let block = engine.engine_block_state() as *mut std::ffi::c_void;
        let stored = |block: *mut std::ffi::c_void| unsafe {
            (
                crate::engine_block_host::hirari_engine_block_root_note(block),
                crate::engine_block_host::hirari_engine_block_scale_type(block),
            )
        };

        assert!(engine.set_project_scale(7, 4), "the in-range pair must be admitted");
        assert_eq!(stored(block), (7, 4));

        // Root pitch classes are 0..=11 and the scale index is the
        // `from_index` range 0..=10 (11 stays refused); a refused pair
        // must not disturb the stored pair a save would write back.
        for (root, scale_type) in [
            (-1, 4),
            (12, 4),
            (i32::MIN, 0),
            (7, -1),
            (7, 11),
            (7, i32::MAX),
        ] {
            assert!(
                !engine.set_project_scale(root, scale_type),
                "root {root} / scale {scale_type} must be refused"
            );
            assert_eq!(
                stored(block),
                (7, 4),
                "a refused pair must leave the stored scale untouched"
            );
        }

        for (root, scale_type) in [(0, 0), (11, 10), (11, 0), (0, 10)] {
            assert!(
                engine.set_project_scale(root, scale_type),
                "root {root} / scale {scale_type} at the shared bounds must be admitted"
            );
            assert_eq!(stored(block), (root, scale_type));
        }
    }
}
