
use crate::audio_buffer_ops::{
    hirari_audio_add_sanitized_stereo, hirari_audio_buffer_storage_channels,
    hirari_audio_buffer_storage_read_pointer, hirari_audio_buffer_storage_samples,
};
use crate::audio_test_tone::hirari_audio_test_tone_render;
use crate::bounce_driver::{
    hirari_bounce_include_inserts, hirari_bounce_offline_active, hirari_bounce_offline_blocks,
    hirari_bounce_offline_thread, hirari_bounce_pre_fader, hirari_bounce_recording_reserved,
    hirari_bounce_target_active, hirari_bounce_target_id, hirari_callback_thread_token,
};
use crate::bus_audio::{
    hirari_bus_audio_accumulate, hirari_bus_audio_read, hirari_bus_audio_replace_post,
    hirari_bus_system_clear,
};
use crate::channel_strip::{
    hirari_channel_strip_is_record_armed, hirari_channel_strip_is_solo,
    hirari_channel_strip_set_gain, hirari_channel_strip_set_pan, hirari_channel_strip_set_solo,
};
use crate::command_host::{
    hirari_engine_audio_command, AUDIO_COMMAND_MUTE, AUDIO_COMMAND_PAN, AUDIO_COMMAND_SOLO,
    AUDIO_COMMAND_VOLUME,
};
use crate::control_room_audio::hirari_control_room_mix_cue;
use crate::control_room_runtime::{
    hirari_control_room_active_cue_bus, hirari_control_room_active_cue_click,
    hirari_control_room_active_cue_gain, hirari_control_room_active_cue_output,
    hirari_control_room_is_cue_bus, hirari_control_room_process_monitor_state,
};
use crate::engine_clock::{hirari_engine_chunk_plan, CHUNK_RESTART_PLAYHEAD};
use crate::engine_input_block::{
    hirari_input_blocks_take_monitor, hirari_input_blocks_take_talkback,
};
use crate::engine_rings::{hirari_engine_command_ring_pop, CommandRecord, EngineRings};
use crate::engine_track::{
    hirari_track_end_edit, hirari_track_prepare, hirari_track_record_state, hirari_track_storage,
    hirari_track_type_byte, STORAGE_ARTICULATION, STORAGE_BUS_STATE, STORAGE_PLUGIN_MIDI,
    STORAGE_RUNTIME, STORAGE_STRIP,
};
use crate::engine_track_table::{hirari_engine_track_count, hirari_engine_track_ptrs};
use crate::forensic_scratchpad::hirari_forensic_scratchpad_reset;
use crate::hot_swap_state::{
    hirari_hot_swap_default_acknowledge, hirari_hot_swap_default_quiesce_requested,
};
use crate::master_limiter::hirari_master_limiter_process;
use crate::master_meter::hirari_master_meter_process;
use crate::master_output::hirari_master_output_process;
use crate::metronome_renderer::{hirari_metronome_is_enabled, hirari_metronome_process};
use crate::midi_buffer_ops::{
    hirari_midi_buffer_add, hirari_midi_buffer_add_note_off, hirari_midi_buffer_add_note_on,
    hirari_midi_buffer_clear, hirari_midi_buffer_create, hirari_midi_buffer_destroy,
    hirari_midi_buffer_event_count, hirari_midi_buffer_event_data,
    hirari_midi_buffer_remaining_capacity, hirari_midi_buffer_sort_owned,
};
use crate::midi_note_edit::ScheduledMidiNoteFfi;
use crate::midi_orchestration::{
    hirari_midi_apply_articulations_from_state, hirari_midi_process_mpe, MpeState,
};
use crate::mpe_manager::{
    hirari_mpe_manager_process_message, hirari_mpe_manager_process_midi,
};
use crate::midi_playback_clock::{
    hirari_midi_playback_panic_pending, hirari_midi_playback_request_panic,
    prepare_block_with_track_chase,
};
use crate::mixer_telemetry::hirari_mixer_track_peaks;
use crate::preview_sampler::{hirari_preview_sampler_is_active, hirari_preview_sampler_render};
use crate::preview_synth::{hirari_preview_synth_process, hirari_preview_synth_reset};
use crate::routing_engine_core::{
    hirari_routing_engine_capture_feedback, hirari_routing_engine_enter_send_pdc_read,
    hirari_routing_engine_inject_feedback, hirari_routing_engine_leave_send_pdc_read,
    hirari_routing_engine_process_track_fanout, hirari_routing_engine_resolve_process_order,
    hirari_routing_engine_send_pdc_snapshot, hirari_routing_engine_should_process,
    hirari_routing_engine_solo_eligible,
};
use crate::routing_fanout::{BusPreFxAdd, RoutingTrackDestination};
use crate::sidechain_manager::{
    hirari_sidechain_engine_publish_source, hirari_sidechain_engine_refresh_source,
};
use crate::tempo::{
    hirari_tempo_map_beats_to_samples, hirari_tempo_map_get_current_bpm,
    hirari_tempo_map_get_signature_before, hirari_tempo_map_samples_to_beats,
};
use crate::track_midi_articulation::{
    hirari_track_midi_all_notes_off, hirari_track_midi_note_off, hirari_track_midi_note_on,
    hirari_track_midi_schedule_note_off, hirari_track_midi_timed_outputs, GeneratedMidiEvent,
    TimedKeySwitchOutput,
};
use crate::track_runtime::{self, hirari_track_runtime_set_muted, TrackRuntime};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

/// `HirariUnifiedEngine::kMaxTracks`, and the width of one metering payload.
const MAX_TRACKS: usize = 256;
/// `HirariUnifiedEngine::TelemetryData::spectrum` bins.
const SPECTRUM_BINS: usize = 512;
/// `HirariUnifiedEngine::kMaxAudioBlockSize`; the click scratch holds one block.
const MAX_BLOCK_FRAMES: usize = 16_384;
/// `BusTrack::kMaxSamples`, the cap on one bus stage and on Send PDC scratch.
const MAX_BUS_FRAMES: usize = 8_192;
/// `RoutingEngine::kMaxNodes`, on top of the tracks a graph order can insert.
const MAX_GRAPH_NODES: usize = MAX_TRACKS + 128;
/// `MidiBuffer::kMaxEventsPerBlock`, the cap one track's MIDI input can hold.
const MAX_MIDI_EVENTS: usize = 1_024;
/// Authored repeat sections published for realtime jumps
/// (batch 574): sections past this cap stay score-only until a
/// later publication replaces the window (declared).
const MAX_REPEAT_SECTIONS: usize = 64;
/// `Track`'s generated-event scratch, the cap on one note's expansion.
const MAX_GENERATED_EVENTS: usize = 128;
/// The preview fallback table's MIDI channels and pitches.
const FALLBACK_CHANNELS: usize = 16;
const FALLBACK_PITCHES: usize = 128;

/// Mirrors `HirariUnifiedEngine::TelemetryData` field for field. The audio
/// callback writes only `count`, the two peak arrays and `version`; every other
/// field stays at its published default, exactly as it did in C++.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HirariEngineTelemetry {
    pub peaks_left: [f32; MAX_TRACKS],
    pub peaks_right: [f32; MAX_TRACKS],
    pub count: u32,
    pub spectrum: [f32; SPECTRUM_BINS],
    pub correlation: f32,
    pub dsp_load: f32,
    pub active_voices: u32,
    pub forensic_audit_hash: u64,
    pub version: u64,
}

impl Default for HirariEngineTelemetry {
    fn default() -> Self {
        Self {
            peaks_left: [0.0; MAX_TRACKS],
            peaks_right: [0.0; MAX_TRACKS],
            count: 0,
            spectrum: [0.0; SPECTRUM_BINS],
            correlation: 0.0,
            dsp_load: 0.0,
            active_voices: 0,
            forensic_audit_hash: 0,
            version: 0,
        }
    }
}

/// The track's role, as the byte [`crate::engine_track`] reports it.
const TRACK_TYPE_MIDI: u8 = 1;
const TRACK_TYPE_INSTRUMENT: u8 = 2;
const TRACK_TYPE_BUS: u8 = 3;

/// Every handle the block borrows from the engine, bound once at creation. The
/// engine owns each of them for at least as long as the returned state.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct HirariEngineBlockHandles {
    pub routing: *mut c_void,
    pub track_table: *mut c_void,
    pub bounce: *mut c_void,
    pub input_blocks: *mut c_void,
    pub control_room: *mut c_void,
    pub mixer_telemetry: *mut c_void,
    pub metronome: *mut c_void,
    pub master_limiter: *mut c_void,
    pub meter: *mut c_void,
    pub tempo: *mut c_void,
    pub bus_system: *mut c_void,
    pub sidechain: *mut c_void,
    pub rings: *mut c_void,
    pub midi_clock: *mut c_void,
    pub midi_snapshots: *mut c_void,
    /// The project's playback expression points: every pitch-bend, CC and
    /// channel-pressure message the notes schedule for the audio callback.
    pub midi_expressions: *mut c_void,
    pub preview_synth: *mut c_void,
    pub preview_sampler: *mut c_void,
    pub mpe: *mut c_void,
    /// The project's MPE voice router: the block feeds it every live and
    /// preview-staged channel message.
    pub mpe_manager: *mut c_void,
    pub macro_control: *mut c_void,
    /// The layout revision the tracks mark and the control side polls, so a
    /// revision read needs no engine accessor.
    pub layout_revision: *mut c_void,
}

/// The graph eligibility the whole block shares: an offline target isolates one
/// stem, otherwise solo-in-place admits soloed tracks plus their upstream
/// contributors and downstream returns over route/send edges.
#[derive(Clone, Copy)]
struct Gating {
    offline_target_active: bool,
    offline_target_id: u32,
    any_solo: bool,
    solo_nodes: [u32; crate::routing_gains::MAX_ROUTING_NODES as usize],
    solo_count: u32,
}

/// Routes one Send edge into a bus's pre-FX stage. The destination table
/// carries the bus handle Rust already owns, so the fanout kernel needs no C++
/// callback of its own.
unsafe extern "C" fn add_bus_pre_fx(
    context: *mut c_void,
    left: *const f32,
    right: *const f32,
    frames: u32,
    gain: f32,
) -> bool {
    if context.is_null() || frames == 0 || frames > MAX_BUS_FRAMES as u32 {
        return false;
    }
    unsafe { hirari_bus_audio_accumulate(context, left, right, frames, gain) }
}

/// The graph window the callback is walking, exactly as the engine's head
/// resolved it. A hot-swap can publish a different table mid-block, so the tail
/// never re-reads it.
#[derive(Clone, Copy, Default)]
struct View<'a> {
    tracks: &'a [*mut c_void],
    map: &'a [*mut c_void],
    /// The device generation this snapshot was published for.
    generation: u64,
}

impl<'a> View<'a> {
    fn active(self) -> &'a [*mut c_void] {
        self.tracks
    }

    /// The id-indexed track map the published snapshot carries, or null when the
    /// window was handed over without one.
    fn track_id(self, id: u32) -> *mut c_void {
        self.map
            .get(id as usize)
            .copied()
            .unwrap_or(ptr::null_mut())
    }
}

/// Cap on the live-MIDI audition queue: one UI poll burst of playing
/// cannot approach it, and a stuck consumer degrades to drop-oldest
/// rather than unbounded growth.
pub(crate) const LIVE_MIDI_QUEUE_CAPACITY: usize = 1024;

/// One live channel-voice message addressed to a track: the wire shape
/// (`status, data1[, data2]`) a CoreMIDI packet carries, before the
/// articulation expansion a timeline note receives at staging.
#[derive(Clone, Copy)]
pub(crate) struct LiveMidiEvent {
    track_id: u32,
    len: u8,
    data: [u8; 3],
}

/// Bounded FIFO behind [`EngineBlockState::live_midi`]. Entries are
/// preallocated to capacity at creation, so a push within the cap (and
/// the drop-oldest pop that precedes an over-cap push) never allocates.
pub(crate) struct LiveMidiQueue {
    entries: VecDeque<LiveMidiEvent>,
    dropped: u64,
}

impl LiveMidiQueue {
    fn new() -> Self {
        Self {
            entries: VecDeque::with_capacity(LIVE_MIDI_QUEUE_CAPACITY),
            dropped: 0,
        }
    }
}

/// Whether `data` is one well-formed channel-voice message: notes,
/// pitchbend, control change and aftertouch are three bytes with both
/// data bytes below 0x80; program change and channel pressure are two.
/// System-voice and malformed bytes are refused at enqueue, never at
/// drain, so the callback only ever expands valid messages.
pub(crate) fn live_midi_message_valid(data: &[u8]) -> bool {
    let Some(&status) = data.first() else {
        return false;
    };
    if !(0x80..=0xef).contains(&status) {
        return false;
    }
    let data_len = if matches!(status & 0xf0, 0xc0 | 0xd0) {
        1
    } else {
        2
    };
    data.len() == data_len + 1 && data[1..].iter().all(|byte| *byte < 0x80)
}

pub struct EngineBlockState {
    routing: *mut c_void,
    track_table: *mut c_void,
    bounce: *mut c_void,
    input_blocks: *mut c_void,
    control_room: *mut c_void,
    mixer_telemetry: *mut c_void,
    metronome: *mut c_void,
    master_limiter: *mut c_void,
    meter: *mut c_void,
    tempo: *mut c_void,
    bus_system: *mut c_void,
    sidechain: *mut c_void,
    rings: *mut c_void,
    midi_clock: *mut c_void,
    midi_snapshots: *mut c_void,
    midi_expressions: *mut c_void,
    preview_synth: *mut c_void,
    preview_sampler: *mut c_void,
    mpe: *mut c_void,
    mpe_manager: *mut c_void,
    macro_control: *mut c_void,
    layout_revision: *mut c_void,
    /// The master fader the tail mixes with, the normalized record-arm wire mode,
    /// the shutdown flag that closes block admission, the count of callbacks in
    /// flight the control thread joins before it replaces a buffer, the
    /// control-plane edit token and the project tonality a save writes back out.
    /// The engine facade held each of these as its own atomic and handed it to
    /// the block one argument per call; they are the block's state now.
    master_gain: AtomicU32,
    auto_record_mode: AtomicU32,
    shutdown: AtomicBool,
    callbacks_in_flight: AtomicU32,
    control_revision: AtomicU64,
    root_note: AtomicI32,
    scale_type: AtomicI32,
    playhead: AtomicU64,
    offline_playhead: AtomicU64,
    playing: AtomicBool,
    live_midi_panic: AtomicBool,
    pending_track_midi_chase: AtomicBool,
    loop_enabled: AtomicBool,
    cycle_start: AtomicU64,
    cycle_end: AtomicU64,
    /// Authored repeat sections for realtime transport jumps
    /// (batch 574): up to [`MAX_REPEAT_SECTIONS`] sample ranges
    /// published by the control thread, with per-section
    /// already-jumped latches the callback sets on jump.
    repeat_count: AtomicU32,
    repeat_starts: [AtomicU64; MAX_REPEAT_SECTIONS],
    repeat_ends: [AtomicU64; MAX_REPEAT_SECTIONS],
    repeat_latched: [AtomicBool; MAX_REPEAT_SECTIONS],
    test_tone: AtomicBool,
    generation: AtomicU64,
    /// The device format the graph was last prepared for, recorded by
    /// [`hirari_engine_block_prepare_tracks`] — the one funnel every
    /// preparation passes through. Control-side edit hosts read it back as the
    /// registration inputs for live audio routing instead of asking C++.
    device_sample_rate: AtomicU64,
    device_block_frames: AtomicU32,
    /// Latest device-callback DSP load (processing time / block budget), f32 bits.
    dsp_load_bits: AtomicU32,
    /// Peak measured callback load since the last reset, f32 bits.
    dsp_load_peak_bits: AtomicU32,
    /// Device callbacks measured since the last reset.
    callback_count: AtomicU64,
    /// Callbacks whose measured processing time exceeded their block budget.
    budget_overruns: AtomicU64,
    config_transition: AtomicBool,
    range_overflow: AtomicBool,
    monitor_offset: AtomicU32,
    talkback_offset: AtomicU32,
    /// The callback's own event collection between timeline scheduling and the
    /// preview voices; a track's input is its own Rust MIDI buffer.
    block_midi: *mut c_void,
    /// Held preview notes per MIDI channel and pitch, so a Note Off released by
    /// a track that no longer exists still closes the fallback voice.
    fallback_notes: *mut [[u32; FALLBACK_PITCHES]; FALLBACK_CHANNELS],
    telemetry: *mut HirariEngineTelemetry,
    telemetry_active: AtomicU32,
    telemetry_lock: AtomicBool,
    telemetry_ids: *mut u32,
    telemetry_left: *mut *const f32,
    telemetry_right: *mut *const f32,
    click: *mut [[f32; MAX_BLOCK_FRAMES]; 2],
    send_pdc: *mut [[f32; MAX_BUS_FRAMES]; 2],
    /// Discard sink for offline stem renders (see `hirari_engine_block_create`).
    stem_sink: *mut [[f32; MAX_BLOCK_FRAMES]; 2],
    destinations: *mut [RoutingTrackDestination; MAX_TRACKS],
    graph_ids: *mut [u32; MAX_TRACKS],
    process_order: *mut [u32; MAX_GRAPH_NODES],
    /// Live-MIDI audition sink (round-15 P1-1): external channel
    /// messages enqueued from the control/UI thread, drained by the
    /// audio callback in staging. Threading: the mutex is taken only
    /// to push one entry or to swap the whole deque out
    /// (`mem::take`), mirroring the master meter's LRA ring precedent
    /// — the callback never holds it while expanding messages into
    /// track buffers, and the atomic pending count below lets the
    /// callback (and the stopped-priming check) skip the lock entirely
    /// when nothing is queued. Over-cap pushes drop the oldest entry
    /// and count it; the callback is never blocked behind allocation
    /// because the queue is preallocated to capacity.
    live_midi: Mutex<LiveMidiQueue>,
    /// Queue length mirrored under the queue lock, so the callback's
    /// fast path and the head's stopped-priming widening read it
    /// without taking the lock.
    live_midi_pending: AtomicU32,
    /// Entries evicted by the drop-oldest cap, for diagnostics/tests.
    live_midi_dropped: AtomicU64,
}

// The handles belong to one engine, and only its serialized audio callback and
// control thread touch this state.
unsafe impl Send for EngineBlockState {}
unsafe impl Sync for EngineBlockState {}

fn block(state: *const c_void) -> Option<&'static EngineBlockState> {
    unsafe { state.cast::<EngineBlockState>().as_ref() }
}

pub(crate) fn request_live_midi_reconciliation(state: *const c_void) {
    if let Some(state) = block(state) {
        state.live_midi_panic.store(true, Ordering::Release);
    }
}

pub(crate) fn request_track_midi_chase(state: *const c_void, runtime: *mut c_void) {
    if let (Some(state), Some(runtime)) = (block(state), track_runtime::runtime(runtime)) {
        runtime.request_midi_chase();
        state
            .pending_track_midi_chase
            .store(true, Ordering::Release);
    }
}

/// The one-block context the playback clock's two callbacks need.
#[derive(Clone, Copy)]
struct MidiStage<'a> {
    state: *const EngineBlockState,
    view: View<'a>,
    sample_rate: f64,
    playhead: u64,
}

unsafe extern "C" fn stage_panic(opaque: *mut c_void) {
    let Some(stage) = (unsafe { opaque.cast::<MidiStage>().as_ref() }) else {
        return;
    };
    unsafe { (*stage.state).reset_preview_voices(stage.view) };
}

unsafe extern "C" fn stage_note(
    opaque: *mut c_void,
    raw: *const ScheduledMidiNoteFfi,
    offset: u64,
    note_off: u8,
) {
    let (Some(stage), Some(note)) = (unsafe { opaque.cast::<MidiStage>().as_ref() }, unsafe {
        raw.as_ref()
    }) else {
        return;
    };
    let state = unsafe { &*stage.state };
    // Batch 585: volta-aware pass filtering — ending notes
    // mute on the wrong pass inside authored repeat sections
    // (shared by realtime and offline staging).
    if note.volta > 0 {
        let (sections, latched) = block_ffi::repeat_snapshot(state);
        if crate::engine_clock::volta_note_suppressed(
            note.start_sample,
            note.volta,
            &sections,
            &latched,
        ) {
            return;
        }
    }
    let channel = note.midi_channel + 1;
    let target = stage.view.track_id(note.track_id);
    if !target.is_null() {
        stage.track_note(target, note, offset, note_off != 0);
        return;
    }
    if note_off != 0 {
        let held = state.held_note(note.midi_channel, note.pitch);
        if !held.is_null()
            && unsafe { *held } > 0
            && unsafe { hirari_midi_buffer_remaining_capacity(state.block_midi) } > 0
        {
            unsafe {
                hirari_midi_buffer_add_note_off(state.block_midi, channel, note.pitch, offset)
            };
            unsafe { *held -= 1 };
        }
        return;
    }
    if unsafe { hirari_midi_buffer_remaining_capacity(state.block_midi) } > 0 {
        unsafe {
            hirari_midi_buffer_add_note_on(
                state.block_midi,
                channel,
                note.pitch,
                note.velocity,
                offset,
                0,
            )
        };
        let held = state.held_note(note.midi_channel, note.pitch);
        if !held.is_null() {
            unsafe { *held += 1 };
        }
    }
}

impl MidiStage<'_> {
    fn track_note(&self, target: *mut c_void, note: &ScheduledMidiNoteFfi, offset: u64, off: bool) {
        let state = unsafe { &*self.state };
        let channel = note.midi_channel + 1;
        if off {
            state.note_off(target, channel, note.pitch, offset, note.articulation_id);
            return;
        }
        let start_beat = unsafe {
            hirari_tempo_map_samples_to_beats(state.tempo, self.playhead + offset, self.sample_rate)
        };
        state.schedule_key_switches(
            target,
            note.articulation_id,
            true,
            start_beat,
            self.sample_rate,
            offset,
        );
        state.note_on(
            target,
            channel,
            note.pitch,
            note.velocity,
            offset,
            note.articulation_id,
        );
        state.schedule_key_switches(
            target,
            note.articulation_id,
            false,
            start_beat,
            self.sample_rate,
            offset,
        );
    }
}

/// Track-local offline MIDI staging. The caller owns the freeze pin, which
/// keeps the track alive and excludes live processing until staging is done.
///
/// The freeze render also stages every sidechain source feeding the target
/// (transitively, deepest inbound sources first): `stage_sidechain_sources`
/// renders each source over the current chunk through its work buffer —
/// the same tap publication the live graph walk performs in
/// `walk_graph` — so insert chains that read sidechain detectors capture
/// this window's signal instead of the last live block's stale tap.
///
/// Routed-in accumulation: audio routed or sent *into* a source by other
/// tracks is accumulated exactly as the live walk accumulates it (see
/// `stage_sidechain_sources` for the model), including send-PDC delay
/// compensation through freeze-local kernels seeded from the live links —
/// live delay histories are never advanced by a freeze. The target's own
/// routed-in audio remains outside the capture, freeze's existing model
/// for the target itself: the target never renders as its own contributor.
pub(crate) struct FreezePlayback<'a> {
    state: &'a EngineBlockState,
    host: *mut c_void,
    track: *mut c_void,
    track_id: u32,
    sample_rate: f64,
    notes: crate::midi_note_edit::PinnedMidiSnapshot<'a>,
    /// Sidechain detector sources inside the staged closure, published
    /// per chunk (in participant walk order).
    sidechain_sources: Vec<u32>,
    /// Every track rendered by the staged walk, in dependency order: a
    /// routed contributor or detector source renders before the node it
    /// feeds. Includes the sidechain sources.
    participants: Vec<u32>,
    /// Snapshotted routed/sent edges out of each participant, applied as
    /// fanout after that participant processes a sub-chunk.
    outbound: std::collections::HashMap<u32, Vec<FreezeRoutedEdge>>,
    /// Freeze-local send-PDC kernels keyed by `(source, destination)`,
    /// seeded settled from the live links' requested delays plus each
    /// source's manual delay evaluated at render position 0 when the
    /// playback is built, and advanced only by the offline fanout. A link
    /// with no live kernel slot has no entry (direct-sum fallback, exactly
    /// as the live fanout treats it). Discarded with the playback; live
    /// delay histories are never touched.
    send_pdc_kernels: std::collections::HashMap<(u32, u32), FreezeSendPdcKernel>,
}

/// One freeze-local send-PDC kernel (a real `SendPdcDelayState` handle,
/// owned exclusively by this freeze render). Created fresh per freeze and
/// destroyed on drop, so no offline audio can leak into live alignment.
struct FreezeSendPdcKernel {
    handle: *mut c_void,
}

impl Drop for FreezeSendPdcKernel {
    fn drop(&mut self) {
        unsafe { crate::routing_graph_pdc::hirari_send_pdc_destroy(self.handle) };
    }
}

/// One routed or sent edge into a staged participant, snapshotted when the
/// freeze playback is built (the freeze pin excludes graph edits while it
/// renders). `send_pre_fader: None` is a normal route (the contributor's
/// post-fader work tap); `Some(pre)` is a send (the contributor's pre- or
/// post-fader send tap).
#[derive(Clone, Copy)]
struct FreezeRoutedEdge {
    destination: u32,
    gain: f32,
    send_pre_fader: Option<bool>,
}

/// The six chunk-sized tap planes published for one sidechain source.
struct ChunkTaps {
    pre_left: Vec<f32>,
    pre_right: Vec<f32>,
    post_left: Vec<f32>,
    post_right: Vec<f32>,
    fader_left: Vec<f32>,
    fader_right: Vec<f32>,
}

impl ChunkTaps {
    fn new(frames: usize) -> Self {
        Self {
            pre_left: vec![0.0; frames],
            pre_right: vec![0.0; frames],
            post_left: vec![0.0; frames],
            post_right: vec![0.0; frames],
            fader_left: vec![0.0; frames],
            fader_right: vec![0.0; frames],
        }
    }
}

/// One sub-chunk of a processed participant's fanout planes (its work tap
/// and both send taps), copied before its session drops so the fanout can
/// sum them into destinations opened one session at a time.
struct NodePlanes {
    work_left: Vec<f32>,
    work_right: Vec<f32>,
    send_pre_left: Vec<f32>,
    send_pre_right: Vec<f32>,
    send_post_left: Vec<f32>,
    send_post_right: Vec<f32>,
    /// The source runtime's manual track delay after it processed this
    /// sub-chunk (automation may have moved it). The freeze-local send
    /// kernels receive it as their additional delay, exactly as the live
    /// fanout passes `runtime.delay_samples()` per block.
    source_delay_samples: u32,
}

impl NodePlanes {
    fn zero(frames: usize) -> Self {
        Self {
            work_left: vec![0.0; frames],
            work_right: vec![0.0; frames],
            send_pre_left: vec![0.0; frames],
            send_pre_right: vec![0.0; frames],
            send_post_left: vec![0.0; frames],
            send_post_right: vec![0.0; frames],
            source_delay_samples: 0,
        }
    }
}

/// The owned gate links' source tracks for one destination, in slot order.
fn freeze_destination_sources(gate: *mut c_void, destination: u32) -> Vec<u32> {
    let total = unsafe {
        crate::sidechain_manager::hirari_sidechain_engine_destination_links(
            gate.cast_const(),
            destination,
            ptr::null_mut(),
            0,
        )
    };
    if total == 0 {
        return Vec::new();
    }
    let mut links = vec![
        crate::sidechain_manager::HirariSidechainDestinationLink::default();
        total as usize
    ];
    let written = unsafe {
        crate::sidechain_manager::hirari_sidechain_engine_destination_links(
            gate.cast_const(),
            destination,
            links.as_mut_ptr(),
            total,
        )
    };
    links.truncate((written.min(total)) as usize);
    links.iter().map(|link| link.source_track).collect()
}

fn dependency_order(
    discovery: &[u32],
    edges: &std::collections::HashMap<u32, Vec<u32>>,
    seeded_done: &[u32],
) -> Vec<u32> {
    let mut done: std::collections::HashSet<u32> =
        seeded_done.iter().copied().collect();
    let mut remaining: Vec<u32> = discovery.to_vec();
    let mut order = Vec::with_capacity(remaining.len());
    while !remaining.is_empty() {
        let Some(position) = remaining.iter().position(|node| {
            edges.get(node).is_none_or(|sources| {
                sources.iter().all(|source| done.contains(source))
            })
        }) else {
            break;
        };
        let node = remaining.remove(position);
        done.insert(node);
        order.push(node);
    }
    order.extend(remaining);
    order
}

/// Orders the sidechain closure `discovery` (BFS order from the target)
/// so every node renders after the sources in `edges` that feed it.
/// The target counts as already rendered (it is the chunk's final
/// consumer). Registration rejects cycles, but a gate-only manual link
/// could form one: a stuck remainder appends in discovery order rather
/// than dropping a source, matching the live walk's stale-tap fallback
/// for a cycle member. Pure so the ordering is testable without a graph.
fn sidechain_render_order(
    discovery: &[u32],
    edges: &std::collections::HashMap<u32, Vec<u32>>,
    target: u32,
) -> Vec<u32> {
    dependency_order(discovery, edges, &[target])
}

/// Automation-store lane kind for the manual track-delay curve, the same
/// lane `TrackRuntime::update_delay_automation` reads per block.
const TRACK_DELAY_AUTOMATION_KIND: u32 = crate::track_automation_store::KIND_TRACK_DELAY;
/// The normalization span of that lane: a value of 1.0 is this many samples
/// of manual delay, matching `update_delay_automation`'s scaling exactly.
const MAX_MANUAL_DELAY_SAMPLES: u32 = 8192;

/// Maps a normalized manual-delay lane value to samples exactly as
/// `TrackRuntime::update_delay_automation` does (clamp, scale, round,
/// bound), so a value evaluated here equals the value the same lane
/// stores into the runtime atomic at that playhead.
fn delay_samples_from_normalized(normalized: f32) -> u32 {
    let requested = (normalized.clamp(0.0, 1.0) * MAX_MANUAL_DELAY_SAMPLES as f32).round() as u32;
    requested.min(MAX_MANUAL_DELAY_SAMPLES)
}
