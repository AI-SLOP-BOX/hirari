use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use super::{
    new_sandbox_host, AraNoteSegmentStaging, SandboxHost, MAX_FRAMES, MAX_MIDI_PAYLOAD_BYTES,
};
use crate::effect_chain_nodes::BlockAudio;
use crate::midi_buffer_ops::MidiView;
use crate::plugin_sandbox_status_text::{
    hirari_plugin_sandbox_failure_name, hirari_plugin_sandbox_state_error_name,
};

/// State IPC is generation-protected. A newly created node must still be
/// able to save/restore before the project manager publishes its first full
/// generation tuple, so each node starts from a unique bootstrap context.
static GENERATION_SEED: AtomicU64 = AtomicU64::new(0);

/// Discovery-probe cache state for one node (round-17 P2-3).
///
/// The `--params` probe is a bounded-but-slow worker launch
/// (default 30s, up to 120s via `HIRARI_PLUGIN_PROBE_TIMEOUT_MS`),
/// so it must never run on the caller thread: paint calls
/// `discovered_parameters` every frame while the PLUGINS screen is
/// up. The first caller claims one probe generation here and spawns
/// a background thread that fills `parameters` when it finishes;
/// until then readers see the empty (not-yet-known) answer, and
/// `pending_generation` makes every later paint a cheap cache read
/// instead of a fresh spawn. A failed/timed-out probe completes
/// with an empty list — the historical semantics — so a node never
/// re-spawns per paint; reinserting the plugin builds a new node
/// with a fresh cache and may probe again.
struct DiscoveredParametersState {
    parameters: Option<Vec<crate::plugin_parameters::PluginParameter>>,
    pending_generation: Option<u64>,
    next_generation: u64,
}

impl DiscoveredParametersState {
    fn new() -> Self {
        Self {
            parameters: None,
            pending_generation: None,
            next_generation: 0,
        }
    }

    fn cached(&self) -> Option<Vec<crate::plugin_parameters::PluginParameter>> {
        self.parameters.clone()
    }

    /// Claims the single background probe attempt for this node.
    /// Returns `None` when a probe already completed (including an
    /// empty failure answer) or is still running.
    fn claim_probe(&mut self) -> Option<u64> {
        if self.parameters.is_some() || self.pending_generation.is_some() {
            return None;
        }
        let generation = self.next_generation.wrapping_add(1);
        let generation = if generation == 0 { 1 } else { generation };
        self.next_generation = generation;
        self.pending_generation = Some(generation);
        Some(generation)
    }

    /// Stores a finished probe answer, but only for the generation
    /// that is still pending — a stale completion can never overwrite
    /// a newer claim. Returns whether the answer was accepted.
    fn complete_probe(
        &mut self,
        generation: u64,
        probed: Vec<crate::plugin_parameters::PluginParameter>,
    ) -> bool {
        if self.pending_generation != Some(generation) {
            return false;
        }
        self.pending_generation = None;
        self.parameters = Some(probed);
        true
    }
}

fn lock_discovered_parameters(
    state: &Mutex<DiscoveredParametersState>,
) -> MutexGuard<'_, DiscoveredParametersState> {
    state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Completion step of the background parameter probe, run on the
/// probe thread (round-18 P2-1/P3-4).
///
/// The host is upgraded from the thread's `Weak` clone: when the
/// upgrade fails the node/host is already gone, so seeding and the
/// cache fill are both skipped — nobody could read either, and
/// filling the orphaned cache would be pure waste. When it
/// succeeds, probe defaults are seeded *if absent only*: a value
/// the user set, or a project/automation restore remembered while
/// the probe was in flight (up to 120s per candidate), must win
/// over the factory default, or the next restart would replay the
/// wrong default. Absent parameters are still seeded exactly as
/// before, so control-plane reads answer like a built-in host.
///
/// Seeding runs before the cache lock is taken, so published
/// parameters always imply seeded defaults (the pre-async inline
/// ordering), and paint is never held behind seeding. Lock
/// ordering: the snapshot slot claim is lock-free and no path
/// holds the cache lock while seeding, so there is no nesting —
/// the cache `Mutex` is taken afterwards, briefly, only to fill.
fn complete_parameter_probe(
    cache: &Mutex<DiscoveredParametersState>,
    host: &Weak<SandboxHost>,
    generation: u64,
    probed: Vec<crate::plugin_parameters::PluginParameter>,
) -> bool {
    let Some(host) = host.upgrade() else {
        return false;
    };
    for parameter in &probed {
        if parameter.max > parameter.min {
            let default =
                (parameter.default - parameter.min) / (parameter.max - parameter.min);
            let _ = host
                .parameter_cache
                .set_if_absent(parameter.id, default.clamp(0.0, 1.0));
        }
    }
    lock_discovered_parameters(cache).complete_probe(generation, probed)
}

/// Runs one claimed probe generation to completion (round-20 S2).
///
/// `probe` is the worker launch plus the `--params` parse; its
/// result goes through `complete_parameter_probe` above. A panic
/// anywhere in that body must not unwind the probe thread with
/// `pending_generation` still set: on a live node the generation
/// would stay pending forever (no re-probe, parameters never
/// fill). The panic arm completes the same generation with the
/// empty failure answer through the same completion path —
/// failed/timed-out probes and spawn failure complete empty, and
/// an empty list seeds nothing. The generation check makes the
/// recovery a no-op if the panic struck after a successful
/// completion, and a dead host still takes the Weak-skip path.
fn run_parameter_probe(
    cache: &Mutex<DiscoveredParametersState>,
    host: &Weak<SandboxHost>,
    generation: u64,
    probe: impl FnOnce() -> Vec<crate::plugin_parameters::PluginParameter>,
) {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let probed = probe();
        complete_parameter_probe(cache, host, generation, probed);
    }));
    if outcome.is_err() {
        complete_parameter_probe(cache, host, generation, Vec::new());
    }
}

pub struct SandboxNode {
    /// Shared so the background parameter probe can seed probe
    /// defaults into the host's value cache when it completes,
    /// without the caller thread ever waiting on the probe. The
    /// probe thread holds only a `Weak` clone (round-18 P3-4): it
    /// must not retain the host — and delay `Drop` teardown — for
    /// the whole probe (up to 120s per candidate) after this node
    /// is gone. The node still owns the lifecycle: `Drop` stops
    /// the worker even if a probe thread briefly outlives the node.
    host: Arc<SandboxHost>,
    /// Control-plane lifecycle serialization. `process` deliberately never
    /// takes it: audio callbacks must not wait for worker control.
    lifecycle: Mutex<()>,
    /// Discovery-probe cache: parameter metadata from the first probe
    /// for this node's plugin, cloned for UI/automation reads.
    /// Shared with the background probe thread (see
    /// `DiscoveredParametersState`).
    parameters: Arc<Mutex<DiscoveredParametersState>>,
}

impl Drop for SandboxNode {
    fn drop(&mut self) {
        // Round-18 P1-1/P2-6 trigger move (declared): the node is the
        // production `Arc<SandboxHost>` owner, so teardown starts here
        // while an `Arc` clone can still be handed to a finisher.
        // Uncontended, `teardown_for_drop_arc` runs the same inline
        // graceful stop the old `host.stop()` call ran (inside
        // `drop_teardown_locked`). If the control lock is contended,
        // the finisher thread owns the clone and locks safely on its
        // own thread, instead of the old bitwise `Mutex` transfer in
        // `Host::Drop` racing the live guard holder. If audio calls
        // outlive the inline drain budget, the finisher releases the
        // plain resources only after drain (or leaks them) rather than
        // munmapping under a descheduled caller. The subsequent field
        // drop of the node's own `Arc` then makes `Host::Drop` a no-op
        // (or defers it to the finisher's clone).
        let host = Arc::clone(&self.host);
        host.teardown_for_drop_arc();
    }
}

fn lock(mutation: &Mutex<()>) -> MutexGuard<'_, ()> {
    mutation.lock().unwrap_or_else(|error| error.into_inner())
}

/// Staged aux planes for one (track, chain-index) sandbox slot,
/// published by `SandboxNode::process` at the collection point where
/// the host staged them (protocol v15) and read by the engine graph
/// walk's aux tap. The entry is preallocated by ENABLE OUTPUTS on the
/// control thread so the audio-thread publish never allocates; a
/// slot with no entry publishes nowhere (the unbound fast path).
struct StagedAuxEntry {
    sequence: u64,
    count: u32,
    planes: Box<[[[f32; MAX_FRAMES]; 2]; crate::plugin_sandbox_host::MAX_AUX_OUTPUT_BUSES]>,
}

fn staged_aux_registry() -> &'static Mutex<
    std::collections::HashMap<(u32, u32), StagedAuxEntry>,
> {
    static REGISTRY: std::sync::OnceLock<
        Mutex<std::collections::HashMap<(u32, u32), StagedAuxEntry>>,
    > = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

/// Monotonic publish counter. The graph walk samples it before its
/// track loop and only taps planes published after that sample, so a
/// muted/bypassed/frozen source (whose chain never ran `process`
/// this block) can never replay stale planes.
static STAGED_AUX_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// The current aux publish sequence (graph-walk freshness gate).
pub(crate) fn current_staged_aux_sequence() -> u64 {
    STAGED_AUX_SEQUENCE.load(Ordering::Acquire)
}

/// Preallocates the staged-planes entry for one slot (control thread,
/// ENABLE OUTPUTS). Idempotent: an existing entry keeps its planes.
pub(crate) fn preallocate_staged_aux_planes(track_id: u32, plugin_index: u32) {
    if track_id == 0 {
        return;
    }
    let mut registry = staged_aux_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    registry
        .entry((track_id, plugin_index))
        .or_insert_with(|| StagedAuxEntry {
            sequence: 0,
            count: 0,
            // SAFETY: the all-zero bit pattern is a valid plane set.
            planes: unsafe { super::zeroed_box() },
        });
}

/// Publishes one collected block's staged aux planes for
/// (`track_id`, `plugin_index`) via `fill` (the host staging copy in
/// production, a synthetic fill in tests) and stamps the entry with
/// the next publish sequence. No entry (slot never ENABLEd) means no
/// publish and no allocation.
pub(crate) fn publish_staged_aux_planes(
    track_id: u32,
    plugin_index: u32,
    fill: &mut dyn FnMut(
        &mut [[[f32; MAX_FRAMES]; 2]; crate::plugin_sandbox_host::MAX_AUX_OUTPUT_BUSES],
    ) -> u32,
) {
    let mut registry = staged_aux_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(entry) = registry.get_mut(&(track_id, plugin_index)) else {
        return;
    };
    entry.count = fill(&mut entry.planes);
    entry.sequence = STAGED_AUX_SEQUENCE.fetch_add(1, Ordering::AcqRel) + 1;
}

/// Copies staged plane `bus` (0-based: plug-in bus `bus + 1`) into
/// the caller's buffers, but only when the entry was published after
/// `min_sequence` (the graph walk's per-block gate). Returns false —
/// buffers untouched — when there is no entry, the publish is stale,
/// or the bus was not staged by the last collected block.
#[allow(clippy::too_many_arguments)]
pub(crate) fn copy_staged_aux_plane(
    track_id: u32,
    plugin_index: u32,
    bus: usize,
    min_sequence: u64,
    left: &mut [f32],
    right: &mut [f32],
) -> bool {
    let registry = staged_aux_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(entry) = registry.get(&(track_id, plugin_index)) else {
        return false;
    };
    if entry.sequence <= min_sequence
        || bus >= crate::plugin_sandbox_host::MAX_AUX_OUTPUT_BUSES
        || bus as u32 >= entry.count
    {
        return false;
    }
    let frames = left.len().min(right.len()).min(MAX_FRAMES);
    left[..frames].copy_from_slice(&entry.planes[bus][0][..frames]);
    right[..frames].copy_from_slice(&entry.planes[bus][1][..frames]);
    for sample in &mut left[frames..] {
        *sample = 0.0;
    }
    for sample in &mut right[frames..] {
        *sample = 0.0;
    }
    true
}

impl SandboxNode {
    pub fn new(plugin_path: &[u8], sample_rate: f64, max_block_size: u32) -> Box<Self> {
        let path = String::from_utf8_lossy(plugin_path).into_owned();
        let host: Arc<SandboxHost> =
            Arc::from(new_sandbox_host(&path, sample_rate, max_block_size, 2, "auto"));
        let instance = GENERATION_SEED.fetch_add(1, Ordering::Relaxed) + 1;
        host.set_generation_context(1, instance, 1, 1);
        Box::new(Self {
            host,
            lifecycle: Mutex::new(()),
            parameters: Arc::new(Mutex::new(DiscoveredParametersState::new())),
        })
    }

    pub fn start(&self) -> bool {
        let _guard = lock(&self.lifecycle);
        self.host.start()
    }

    pub fn stop(&self) {
        let _guard = lock(&self.lifecycle);
        self.host.stop();
    }

    pub fn is_alive(&self) -> bool {
        self.host.is_alive()
    }

    pub fn failure_code(&self) -> u8 {
        self.host.failure()
    }

    pub fn recovery_failed(&self) -> bool {
        self.host.recovery_failed()
    }

    pub fn failure_text(&self) -> *const c_char {
        hirari_plugin_sandbox_failure_name(self.host.failure())
    }

    pub fn poll_health(&self) -> bool {
        let _guard = lock(&self.lifecycle);
        self.host.poll_health() && !self.host.recovery_failed()
    }

    pub fn restart(&self, force: bool) -> bool {
        let _guard = lock(&self.lifecycle);
        self.host.restart(force)
    }

    pub fn auto_restart(&self) -> bool {
        let _guard = lock(&self.lifecycle);
        self.host.auto_restart()
    }

    pub fn can_retry(&self) -> bool {
        self.host.can_retry()
    }

    pub fn can_auto_retry(&self) -> bool {
        self.host.can_auto_retry()
    }

    /// A worker block size is not plugin latency, so latency stays zero and
    /// PDC never inserts a fabricated one-block delay.
    pub fn prepare(&self, sample_rate: f64, block_size: u32) {
        let _guard = lock(&self.lifecycle);
        let _ = self.host.prepare(sample_rate, block_size);
    }

    /// Clears the recovery latch, the overrun streak and the quarantine edge
    /// without touching the worker's DSP state or taking lifecycle locks.
    pub fn reset(&self) {
        self.host.reset_recovery();
    }

    pub fn set_parameter(&self, parameter_id: u32, value: f32, sample_offset: u32) {
        let value = f64::from(value);
        if !value.is_finite() {
            return;
        }
        // Keep the normalized snapshot even when the bounded realtime queue
        // is temporarily full; lifecycle recovery replays it before audio
        // resumes. CLAP and VST3 ids are sparse, so the queue is keyed by
        // native id rather than treated as an array index.
        let _ = self.host.remember_parameter(parameter_id, value);
        let _ = self
            .host
            .enqueue_parameter_change(parameter_id, value, sample_offset);
    }

    pub fn parameter(&self, parameter_id: u32) -> f32 {
        let mut value = 0.0_f64;
        if self.host.parameter_value(parameter_id, &mut value) && value.is_finite() {
            (value.clamp(0.0, 1.0)) as f32
        } else {
            0.0_f32
        }
    }

    pub fn is_midi_instrument(&self) -> bool {
        self.host.is_midi_instrument()
    }

    /// Staged extra stereo output buses from the last collected
    /// block (protocol v15); see `SandboxHost::aux_output_bus_count`.
    /// No engine consumer reads these yet — aux routing is a later
    /// wave — but the transport is complete and tested at the host
    /// staging seam.
    pub fn aux_output_bus_count(&self) -> u32 {
        self.host.aux_output_bus_count()
    }

    pub fn copy_aux_output_bus(&self, bus: u32, left: &mut [f32], right: &mut [f32]) -> bool {
        self.host.copy_aux_output_bus(bus, left, right)
    }

    /// Publishes this block's staged aux planes into the graph walk's
    /// staging registry, keyed by the (track, chain-index) context
    /// the realtime traversal stamped before `process`. Runs only on
    /// a produced (collected) block, so the planes are the same block
    /// whose main pair the chain traversal just mixed — never stale
    /// staging from a lagged pipeline. No ENABLEd binding for the
    /// slot means the registry has no entry and this is a no-op.
    fn publish_staged_aux_planes(&self) {
        let (track_id, plugin_index) = self.host.aux_staging_context();
        if track_id == 0 {
            return;
        }
        publish_staged_aux_planes(track_id, plugin_index, &mut |out| {
            self.host.copy_staged_aux_planes(out)
        });
    }

    pub fn latency_samples(&self) -> u32 {
        self.host.latency_samples()
    }

    /// Parameter metadata for this node's plugin, without ever
    /// probing on the caller thread (round-17 P2-3). Returns the
    /// cached answer when the background probe has completed;
    /// otherwise returns empty immediately — the first caller claims
    /// the node's single probe generation and spawns the background
    /// probe, later callers (paint) just re-read the cache. A
    /// failed/timed-out probe caches empty for this node's lifetime,
    /// exactly as the old synchronous probe cached its empty answer;
    /// reinserting the plugin creates a new node and re-probes.
    pub(crate) fn discovered_parameters(&self) -> Vec<crate::plugin_parameters::PluginParameter> {
        let claim = {
            let mut guard = lock_discovered_parameters(&self.parameters);
            if let Some(cached) = guard.cached() {
                return cached;
            }
            guard.claim_probe()
        };
        if let Some(generation) = claim {
            let path = self.host.plugin_path();
            self.spawn_parameter_probe(generation, path);
        }
        Vec::new()
    }

    /// Runs the one-shot `--params` probe on a background thread and
    /// fills this node's cache on completion. Spawning is the only
    /// caller-thread work (a thread launch, never the probe itself).
    /// A thread that cannot start completes the generation with the
    /// empty failure answer, so paint can never spin respawning; a
    /// panicking probe body completes it empty the same way (see
    /// `run_parameter_probe`) instead of stranding it pending.
    fn spawn_parameter_probe(&self, generation: u64, path: String) {
        let cache = Arc::clone(&self.parameters);
        // Weak, not Arc (round-18 P3-4): the probe can run for the
        // sum of the candidate timeouts, and an Arc clone here
        // would retain the whole host (worker, mapping, staging
        // buffers) and delay `Drop` teardown long after the node
        // is gone. Completion upgrades; a dead host means the node
        // is being torn down and the result would be discarded.
        let host = Arc::downgrade(&self.host);
        let spawned = std::thread::Builder::new()
            .name("plugin-parameter-probe".into())
            .spawn(move || {
                run_parameter_probe(&cache, &host, generation, || {
                    crate::plugin_catalog::probe_worker_parameters(&path)
                        .map(|json| super::parse_discovered_parameters(&json))
                        .unwrap_or_default()
                });
            });
        if spawned.is_err() {
            lock_discovered_parameters(&self.parameters).complete_probe(generation, Vec::new());
        }
    }

    pub fn parameter_count(&self) -> u32 {
        self.discovered_parameters().len() as u32
    }

    pub fn parameter_ids(&self) -> Vec<u32> {
        self.discovered_parameters()
            .into_iter()
            .map(|parameter| parameter.id)
            .collect()
    }

    pub fn parameter_name(&self, parameter_id: u32) -> String {
        self.discovered_parameters()
            .into_iter()
            .find(|parameter| parameter.id == parameter_id)
            .map(|parameter| parameter.name)
            .unwrap_or_default()
    }

    pub fn set_sidechain_context(&self, gate: *mut c_void, track: u32, plugin: u32) {
        self.host.set_sidechain_context(gate, track, plugin);
    }

    /// Publishes one ARA audio window into the worker mailbox.
    /// See `SandboxHost::publish_ara_audio_window`.
    pub fn publish_ara_audio_window(
        &self,
        start_frame: u64,
        channels: u32,
        left: &[f32],
        right: &[f32],
    ) -> bool {
        self.host
            .publish_ara_audio_window(start_frame, channels, left, right)
    }

    /// Records the live-session request; binds on next restart.
    pub fn set_ara_session(
        &self,
        enabled: bool,
        sample_count: u64,
        sample_rate: f64,
        channels: u32,
    ) -> bool {
        self.host
            .set_ara_session(enabled, sample_count, sample_rate, channels)
    }

    /// Whether this node's worker bound its live ARA session.
    pub fn ara_session_active(&self) -> bool {
        self.host.ara_session_active()
    }

    /// Whether a harvest request is currently armed (batch 454).
    pub fn ara_harvest_requested(&self) -> bool {
        self.host.ara_harvest_requested()
    }

    /// Asks the worker to harvest analyzed note segments.
    pub fn request_ara_harvest(&self) -> bool {
        self.host.request_ara_harvest()
    }

    /// Copies the latest harvested note-segment snapshot.
    pub fn copy_ara_note_segments(&self, out: &mut [AraNoteSegmentStaging]) -> u32 {
        self.host.copy_ara_note_segments(out)
    }

    /// Caches a persisted ARA archive for restore at next start.
    pub fn set_ara_archive(&self, id: &str, bytes: &[u8]) -> bool {
        self.host.set_ara_archive(id, bytes)
    }

    /// Stores the live ARA archive from the worker and caches it.
    pub fn store_ara_archive(&self) -> Option<(String, Vec<u8>)> {
        self.host.store_ara_archive()
    }

    /// ARA editor-view lifecycle report from the worker mailbox.
    pub fn ara_editor_view_state(&self) -> (bool, bool, bool) {
        self.host.ara_editor_view_state()
    }

    /// Records the host native parent handle for editor attach.
    pub fn set_ara_editor_parent_handle(&self, handle: u64) -> bool {
        self.host.set_ara_editor_parent_handle(handle)
    }

    /// The host-cached native parent handle for editor attach
    /// (0 = no offer). Snapshotted by the editor-close rollback.
    pub fn ara_editor_parent_handle(&self) -> u64 {
        self.host.ara_editor_parent_handle()
    }

    /// Whether the worker attached its native editor view.
    pub fn ara_editor_view_attached(&self) -> bool {
        self.host.ara_editor_view_attached()
    }

    /// ARA editor size handshake (protocol v14): preferred/requested
    /// sizes, host-published content scale, and the resize-dirty
    /// flag from the worker mailbox.
    pub fn ara_editor_size_state(&self) -> (u32, u32, u32, u32, f32, bool) {
        self.host.ara_editor_size_state()
    }

    /// Publishes the sanitized host content scale for editor views.
    /// Returns the scale actually published, or `None` when the
    /// input was rejected (previous published scale kept).
    pub fn set_ara_editor_content_scale(&self, scale: f32) -> Option<f32> {
        self.host.set_ara_editor_content_scale(scale)
    }

    /// Clears the worker's editor resize-dirty flag (ack semantics:
    /// dirty only; the requested size stays as last-known).
    pub fn ack_ara_editor_resize(&self) -> bool {
        self.host.ack_ara_editor_resize()
    }

    /// One realtime block. A false return tells the chain traversal to keep
    /// the block silent; MIDI the worker already consumed is cleared.
    pub fn process(&self, audio: &BlockAudio, midi: &mut MidiView) -> bool {
        let frames = audio.samples();
        let channels = audio.channels();
        let mut produced = false;
        if self.host.is_alive() {
            self.host.reset_staged_midi();
            for index in 0..midi.len() {
                if let Some((sample_offset, articulation_id, data)) = midi.event(index) {
                    let _ =
                        self.host
                            .stage_input_midi(sample_offset, articulation_id, data, frames);
                }
            }
            let left = audio.plane(0);
            let right = audio.plane(1);
            let blocked = (channels > 0 && left.is_null()) || (channels > 1 && right.is_null());
            if !blocked {
                let left_slice = if channels > 0 {
                    unsafe { std::slice::from_raw_parts_mut(left, frames as usize) }
                } else {
                    &mut []
                };
                let right_slice = if channels > 1 {
                    unsafe { std::slice::from_raw_parts_mut(right, frames as usize) }
                } else {
                    &mut []
                };
                let flags = self.host.process(left_slice, right_slice, channels, frames);
                if (flags & 2) != 0 {
                    midi.clear();
                } else if (flags & 1) != 0 {
                    produced = true;
                    // Collect the worker's output MIDI into the caller's
                    // buffer. The input events are already present, so one
                    // sort at the boundary restores monotonic offsets.
                    let count = self.host.output_midi_count();
                    let mut payload = [0_u8; MAX_MIDI_PAYLOAD_BYTES];
                    for index in 0..count {
                        let mut sample_offset = 0_u64;
                        let mut articulation_id = 0_u8;
                        let size = self.host.copy_output_midi(
                            index,
                            &mut sample_offset,
                            &mut articulation_id,
                            &mut payload,
                        ) as usize;
                        if size > 0 && sample_offset < u64::from(frames) {
                            midi.add(sample_offset, &payload[..size], articulation_id);
                        }
                    }
                    midi.sort();
                }
                if produced {
                    // The host staged this collected block's aux
                    // planes beside the main pair; publish them for
                    // the graph walk's aux tap (no-op unbound).
                    self.publish_staged_aux_planes();
                }
            }
        }
        // Overrun streak, failure latch and MIDI invalidation are classified
        // in the host; only the resulting flags cross back here.
        let deadline_missed = self.host.take_last_process_overrun();
        let completed_late = self.host.take_completed_sequence_overrun();
        let outcome = self
            .host
            .observe_block(deadline_missed, completed_late, produced);
        if !produced {
            audio.clear();
        }
        if !produced && (outcome & 2) != 0 {
            midi.clear();
        }
        produced && !self.host.recovery_failed()
    }

    pub fn record_input_midi_rejection(&self) {
        self.host.record_input_midi_rejection();
    }

    pub fn take_dropped_output_midi(&self) -> u32 {
        self.host.take_dropped_output_midi()
    }

    pub fn take_mailbox_overruns(&self) -> u32 {
        self.host.take_mailbox_overruns()
    }

    pub fn take_input_midi_truncations(&self) -> u32 {
        self.host.take_input_midi_truncations()
    }

    /// 0 clears the block, 1 quarantines the worker.
    pub fn recovery_mode(&self) -> u32 {
        u32::from(self.host.recovery_failed())
    }

    pub fn state_error_code(&self) -> u8 {
        self.host.state_error_code()
    }

    pub fn state_error_text(&self) -> *const c_char {
        hirari_plugin_sandbox_state_error_name(self.host.state_error_code())
    }

    pub fn max_frames() -> u32 {
        MAX_FRAMES as u32
    }

    pub fn max_payload_bytes() -> usize {
        MAX_MIDI_PAYLOAD_BYTES
    }

    pub fn state(&self) -> Vec<u8> {
        let _guard = lock(&self.lifecycle);
        self.host.get_state()
    }

    pub fn restore_state(&self, data: &[u8]) -> bool {
        let _guard = lock(&self.lifecycle);
        let restored = self.host.set_state(data);
        if !restored {
            self.host.latch_recovery_failure();
        }
        restored
    }
}
