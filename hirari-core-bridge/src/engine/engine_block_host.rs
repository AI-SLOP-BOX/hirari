//! Rust owns the engine's block: the admission head, the graph walk and the
//! signal that leaves it.
//!
//! The C++ callback used to gate the block, wrap the playhead over the cycle,
//! drain the track commands, stage the timeline's MIDI into every track, render
//! the built-in preview voices, then stage each track's block, inject feedback,
//! feed the live driver input, publish the routing destination table, walk the
//! graph in process order fanning each track into its buses and the master, and
//! finally capture feedback, publish metering, render the metronome, scale and
//! limit the master, measure it, mix the Control Room cue and advance the
//! playhead -- 500 lines of realtime policy inlined in `processBlock`, plus the
//! transport atomics, the click scratch and the double-buffered telemetry
//! handoff. The engine binds its handles once into this state and calls
//! [`hirari_engine_block_begin`], [`hirari_engine_block_route`] and
//! [`hirari_engine_block_finish`] around the device buffer it is rendering.
//!
//! Tracks are Rust objects ([`crate::engine_track`]), and every read and write
//! the block makes on one is a direct call on the storage handle it asks for by
//! kind -- the runtime, the channel strip, the articulation state, the MIDI input
//! buffer and a bus's stage. The only protocol still around a store write is the
//! control-edit pair: drop the frozen render before it, bump the layout revision
//! after it. Every tap buffer the walk reads is already bound in the track's
//! [`TrackRuntime`].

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

/// The manual delay a freeze render starts from for one source track:
/// its delay-automation lane evaluated at render position 0, or
/// `base_delay_samples` (the runtime's current atomic) when the lane is
/// empty or absent.
///
/// This is the same sampling the offline fanout applies per sub-chunk —
/// `process_accumulated` at playhead 0 runs `update_delay_automation(0)`
/// into the atomic, and the fanout then passes that atomic as the send
/// kernel's additional delay — evaluated here at build time so the
/// settled seed total matches the first sub-chunk's requested total.
/// The live atomic instead holds the lane value at the last live
/// playhead (or the base manual delay when no lane exists), which
/// differs from the value at 0 whenever automation moved the delay
/// between position 0 and the current playhead; seeding from it made
/// the first sub-chunk run a spurious ≤64-sample crossfade from the
/// stale total to the render-start total. The evaluation uses a local
/// hint cursor, never the store's live hint, so seeding does not move
/// the live automation scan position (the evaluator's binary-search
/// fallback would make either cursor correct, but the live one is not
/// this render's to move).
fn manual_delay_at_render_start(base_delay_samples: u32, automation: *mut c_void) -> u32 {
    if automation.is_null() {
        return base_delay_samples;
    }
    let mut count = 0usize;
    let points = unsafe {
        crate::track_automation_store::hirari_track_automation_store_points(
            automation,
            TRACK_DELAY_AUTOMATION_KIND,
            &mut count,
        )
    };
    if points.is_null() || count == 0 {
        return base_delay_samples;
    }
    let mut hint = 0usize;
    let normalized = unsafe {
        crate::realtime_automation::hirari_realtime_automation_evaluate(
            points.cast(),
            count,
            0.0,
            &mut hint,
        )
    };
    delay_samples_from_normalized(normalized)
}

impl FreezePlayback<'_> {
    /// Handles must belong to the same live engine and outlive the render.
    pub(crate) unsafe fn new(
        host: *mut c_void,
        track: *mut c_void,
        track_id: u32,
        sample_rate: u32,
    ) -> Option<Self> {
        let state = block(crate::engine_session::handle_of_host(
            host,
            crate::engine_session::H_ENGINE_BLOCK,
        ))?;
        let store = unsafe {
            state
                .midi_snapshots
                .cast::<crate::midi_note_edit::MidiSnapshotStore>()
                .as_ref()
        }?;
        let mut playback = Self {
            state,
            host,
            track,
            track_id,
            sample_rate: f64::from(sample_rate),
            notes: store.pin_snapshot()?,
            sidechain_sources: Vec::new(),
            participants: Vec::new(),
            outbound: std::collections::HashMap::new(),
            send_pdc_kernels: std::collections::HashMap::new(),
        };
        playback.resolve_participants();
        Some(playback)
    }

    /// Every track id in the live table, read under the tracks lock (the
    /// guard drops before any session opens, since sessions take the same
    /// non-recursive lock). Empty when the graph cannot be pinned: the
    /// routed closure then degrades to detector edges among the sidechain
    /// sources themselves.
    fn candidate_track_ids(&self) -> Vec<u32> {
        let Some(guard) = crate::track_session::GraphLock::acquire(self.host) else {
            return Vec::new();
        };
        let count = unsafe { hirari_engine_track_count(self.state.track_table) };
        let pointers = unsafe { hirari_engine_track_ptrs(self.state.track_table) };
        if pointers.is_null() || count == 0 {
            return Vec::new();
        }
        let _ = &guard;
        let mut ids: Vec<u32> = Vec::new();
        for &track in unsafe { slice::from_raw_parts(pointers, count) } {
            if track.is_null() {
                continue;
            }
            if let Some(runtime) = self.state.runtime(track) {
                let id = runtime.track_id();
                if id != 0 && !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        ids.sort_unstable();
        ids
    }

    /// Collects everything the staged walk must render, as one combined
    /// inbound closure over the target:
    ///
    /// - the target expands over sidechain detector edges only (its own
    ///   routed-in audio stays outside the capture, as before);
    /// - every other participant expands over detector edges *and*
    ///   routed/sent edges (route or send gain > 0 in the routing kernel,
    ///   snapshotted here), because a contributor's own routed-in audio
    ///   and detector feeds shape what it fans out;
    /// - sidechain inbound comes from the gate slots the sandbox delivery
    ///   path reads, so a link registered without its persistent route
    ///   record still stages.
    ///
    /// The visited set bounds the closure at one render per track, so a
    /// routing cycle cannot loop or duplicate a participant; the walk
    /// order below falls back to discovery order for a stuck cycle
    /// remainder. The target is never a participant, even if an edge
    /// points back at it.
    fn resolve_participants(&mut self) {
        use std::collections::{HashMap, HashSet, VecDeque};
        let candidates = self.candidate_track_ids();
        let mut combined: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut detector_sources: HashSet<u32> = HashSet::new();
        let mut outbound: HashMap<u32, Vec<FreezeRoutedEdge>> = HashMap::new();
        let mut visited: HashSet<u32> = HashSet::from([self.track_id]);
        let mut discovery: Vec<u32> = Vec::new();
        let mut queue: VecDeque<(u32, bool)> = VecDeque::from([(self.track_id, false)]);
        while let Some((destination, expand_routed)) = queue.pop_front() {
            let mut inbound: Vec<u32> = Vec::new();
            for source in freeze_destination_sources(self.state.sidechain, destination) {
                if source != 0 && source != destination {
                    detector_sources.insert(source);
                    if !inbound.contains(&source) {
                        inbound.push(source);
                    }
                }
            }
            if expand_routed {
                for &candidate in &candidates {
                    if candidate == 0 || candidate == destination || candidate == self.track_id {
                        continue;
                    }
                    let route_gain = unsafe {
                        crate::routing_engine_core::hirari_routing_engine_connection_gain(
                            self.state.routing,
                            candidate,
                            destination,
                        )
                    };
                    if route_gain.is_finite() && route_gain > 0.0 {
                        outbound.entry(candidate).or_default().push(FreezeRoutedEdge {
                            destination,
                            gain: route_gain,
                            send_pre_fader: None,
                        });
                        if !inbound.contains(&candidate) {
                            inbound.push(candidate);
                        }
                    }
                    let send_gain = unsafe {
                        crate::routing_engine_core::hirari_routing_engine_send_gain(
                            self.state.routing,
                            candidate,
                            destination,
                        )
                    };
                    if send_gain.is_finite() && send_gain > 0.0 {
                        let pre_fader = unsafe {
                            crate::routing_engine_core::hirari_routing_engine_send_pre_fader(
                                self.state.routing,
                                candidate,
                                destination,
                            )
                        };
                        outbound.entry(candidate).or_default().push(FreezeRoutedEdge {
                            destination,
                            gain: send_gain,
                            send_pre_fader: Some(pre_fader),
                        });
                        if !inbound.contains(&candidate) {
                            inbound.push(candidate);
                        }
                    }
                }
            }
            inbound.sort_unstable();
            inbound.dedup();
            for &node in &inbound {
                if visited.insert(node) {
                    discovery.push(node);
                    queue.push_back((node, true));
                }
            }
            combined.insert(destination, inbound);
        }
        let participant_set: HashSet<u32> = discovery.iter().copied().collect();
        let mut filtered: HashMap<u32, Vec<u32>> = HashMap::new();
        for node in &discovery {
            let deps = combined
                .get(node)
                .map_or_else(Vec::new, |inbound| {
                    inbound
                        .iter()
                        .copied()
                        .filter(|dep| participant_set.contains(dep))
                        .collect()
                });
            filtered.insert(*node, deps);
        }
        self.participants = dependency_order(&discovery, &filtered, &[]);
        self.sidechain_sources = self
            .participants
            .iter()
            .copied()
            .filter(|id| detector_sources.contains(id))
            .collect();
        for edges in outbound.values_mut() {
            edges.sort_by_key(|edge| {
                (
                    edge.destination,
                    edge.send_pre_fader.map_or(0, |pre| if pre { 1 } else { 2 }),
                )
            });
        }
        self.outbound = outbound;
        self.seed_freeze_send_pdc_kernels();
    }

    /// The source track's manual delay at render position 0 (0 when the
    /// source cannot be opened; it then renders nothing anyway). The
    /// runtime atomic alone would be the value at the current live
    /// playhead, so the delay lane is evaluated at 0 instead (see
    /// `manual_delay_at_render_start`); automation may still move the
    /// delay during the render — the fanout passes the post-process
    /// value per sub-chunk, so only the settled seed total uses this read.
    fn source_track_delay_at_render_start(&self, source: u32) -> u32 {
        let Some(session) = crate::track_session::TrackSession::open(self.host, source) else {
            return 0;
        };
        let Some(runtime) = track_runtime::runtime(session.runtime()) else {
            return 0;
        };
        manual_delay_at_render_start(runtime.delay_samples(), session.automation())
    }

    /// Seeds one freeze-local send-PDC kernel per outbound send link that
    /// has a live kernel slot, settled at the render-start total delay
    /// (`requested` PDC + the source's manual track delay evaluated at
    /// render position 0). Links without a live slot get no kernel: the
    /// live fanout sums their taps uncompensated (manual delay
    /// included), and the freeze fanout keeps that fallback byte-for-byte.
    ///
    /// Seeding settles instead of cloning ring contents, deliberately: the
    /// live rings hold audio from whatever the transport played before the
    /// freeze pin, at timeline positions unrelated to the capture window.
    /// Cloning them would replay that stale audio into the snapshot's first
    /// `delay` samples — the stale-tap class this render exists to avoid —
    /// and tie the capture to pre-freeze playback history. Zero-history
    /// settled kernels match the freeze-from-playhead-zero reset every
    /// participant already gets, which is also why the manual-delay half
    /// of the seed is the lane value at position 0 rather than the atomic
    /// at build time: the first sub-chunk's fanout passes exactly that
    /// position-0 value, so the kernel starts settled instead of running
    /// a spurious crossfade from wherever the live playhead had moved
    /// the delay. The one behavioural approximation: a live kernel caught
    /// mid-64-sample-transition at pin time is seeded settled at the
    /// render-start total, skipping the remainder of that crossfade
    /// (bounded to the ≤64 samples of that link); delay changes during
    /// the render still transition in the freeze-local kernel exactly as
    /// live.
    fn seed_freeze_send_pdc_kernels(&mut self) {
        let mut send_links: Vec<(u32, u32)> = Vec::new();
        for (source, edges) in &self.outbound {
            for edge in edges {
                if edge.send_pre_fader.is_some()
                    && !send_links.contains(&(*source, edge.destination))
                {
                    send_links.push((*source, edge.destination));
                }
            }
        }
        let mut kernels: std::collections::HashMap<(u32, u32), FreezeSendPdcKernel> =
            std::collections::HashMap::new();
        for (source, destination) in send_links {
            let Some(snapshot) =
                (unsafe { hirari_routing_engine_send_pdc_snapshot(self.state.routing, source, destination) })
            else {
                continue;
            };
            let handle = crate::routing_graph_pdc::hirari_send_pdc_create();
            if handle.is_null() {
                continue;
            }
            unsafe {
                crate::routing_graph_pdc::send_pdc_seed_settled(
                    handle,
                    snapshot.requested,
                    self.source_track_delay_at_render_start(source),
                )
            };
            kernels.insert((source, destination), FreezeSendPdcKernel { handle });
        }
        self.send_pdc_kernels = kernels;
    }

    pub(crate) fn track_end(&self) -> u64 {
        self.notes.track_end(self.track_id)
    }

    pub(crate) fn notes_are_current(&self) -> bool {
        self.notes.track_is_current(self.track_id)
    }

    /// The engine's sidechain gate handle, for arming a runtime whose
    /// insert chain reads detector taps (`copy_link` in the sandbox
    /// submit path). The live walk stamps it per block; the offline loop
    /// stamps it per chunk instead.
    pub(crate) fn sidechain_gate(&self) -> *mut c_void {
        self.state.sidechain
    }

    fn sidechain_generation(&self) -> u64 {
        self.state.generation.load(Ordering::Relaxed).max(1)
    }

    fn bpm_at(&self, playhead: u64) -> f64 {
        unsafe { crate::tempo::bpm_at_sample(self.state.tempo, playhead) }
    }

    fn reset_track_notes(&self, track: *mut c_void) {
        self.state.clear_midi(track);
        self.state.all_notes_off(track, 0);
    }

    pub(crate) fn reset_notes(&self) {
        self.reset_track_notes(self.track);
    }

    /// Restarts every staged participant's offline state (strip, chain,
    /// built-in instrument, hints, delay line), clears its staged MIDI and
    /// its bus stages, exactly as the target's reset does, so the render is
    /// deterministic from playhead zero and no offline tail leaks into
    /// live playback. Participants cover the detector sources and every
    /// routed contributor whose offline render mutated processor state.
    pub(crate) fn reset_sidechain_sources(&self) {
        for &participant_id in &self.participants {
            let Some(session) =
                crate::track_session::TrackSession::open(self.host, participant_id)
            else {
                continue;
            };
            unsafe {
                crate::track_runtime::hirari_track_runtime_reset_for_offline_render(
                    session.runtime(),
                )
            };
            self.reset_track_notes(session.track());
            let bus = self.state.bus_state(session.track());
            if !bus.is_null() {
                unsafe { crate::bus_audio::hirari_bus_audio_clear(bus, MAX_BUS_FRAMES as u32) };
            }
        }
    }

    pub(crate) fn stage(&self, runtime: *mut c_void, playhead: u64, frames: u32) {
        self.stage_track(self.track, runtime, self.track_id, playhead, frames);
    }

    fn stage_track(
        &self,
        track: *mut c_void,
        runtime: *mut c_void,
        track_id: u32,
        playhead: u64,
        frames: u32,
    ) {
        if playhead != 0 {
            self.state.clear_midi(track);
        }
        let bpm = self.bpm_at(playhead);
        unsafe { track_runtime::hirari_track_runtime_set_transport(runtime, bpm, 1) };
        let stage = MidiStage {
            state: self.state,
            view: View::default(), // Freeze supplies the track directly.
            sample_rate: self.sample_rate,
            playhead,
        };
        let end = playhead + u64::from(frames);
        self.notes.schedule(
            playhead..end,
            crate::midi_note_edit::MidiChase::None,
            1,
            |note, offset, off| {
                if note.track_id == track_id {
                    stage.track_note(track, note, offset, off);
                }
            },
        );
    }

    /// Renders the whole staged closure over `[playhead, playhead + frames)`
    /// and publishes every detector source's taps before the target's
    /// chain runs. A participant that cannot be resolved or prepared
    /// contributes silence — deterministic, and never the previous
    /// block's tap replayed as if it were this window's signal.
    ///
    /// Accumulation model (mirrors the live `walk_graph` + fanout, run as
    /// one bounded offline walk per freeze chunk):
    ///
    /// - Cadence: the chunk renders in sub-chunks of the smallest work
    ///   capacity among resolvable participants (also capped at the bus
    ///   stage cap when a bus participates), so every participant
    ///   processes the same timeline window in the same step, exactly as
    ///   one live block. Each participant renders exactly once per
    ///   sub-chunk, in dependency order (routed contributors and detector
    ///   sources before the nodes they feed; a cycle remainder keeps
    ///   discovery order and its back-edges contribute nothing that
    ///   sub-chunk, as a live fanout into an already-walked node is
    ///   cleared unread at the next block).
    /// - Per sub-chunk, every participant is staged first (its MIDI for
    ///   the window scheduled, its work buffer cleared, its bus stages
    ///   cleared), then walked in order: a bus reads its pre-FX stage
    ///   into its work buffer, `process_accumulated` runs its regions,
    ///   MIDI, inserts and finalize on top of whatever earlier fanout
    ///   accumulated (mute, deactivation and a frozen snapshot honoured
    ///   inside, solo gating not applied — the freeze capture model),
    ///   a detector source publishes this sub-chunk's taps at once (so a
    ///   consumer source later in the same sub-chunk reads this window,
    ///   not a stale tap), a bus replaces its post stage, and the node
    ///   fans out: a normal route contributes its post-fader work tap at
    ///   the route gain, a send contributes its pre- or post-fader send
    ///   tap (the send's snapshotted tap point) at the send gain — into
    ///   a bus destination's pre-FX stage, into a non-bus destination's
    ///   work buffer for routes, and nowhere for a send into a non-bus
    ///   destination (the live kernel drops those too). Non-finite
    ///   contribution samples sum as silence.
    /// - Routes fan out as a stateless gain/tap sum. Sends into a bus run
    ///   through freeze-local send-PDC kernels (`seed_freeze_send_pdc_kernels`):
    ///   real kernel instances seeded settled at build time from the live
    ///   links' requested PDC plus each source's manual delay evaluated at
    ///   render position 0, advanced only by this walk and discarded at
    ///   render end, so live delay histories stay byte-identical and no
    ///   freeze audio leaks into later live sends. Links without a live
    ///   kernel slot keep the direct uncompensated sum, mirroring the live
    ///   fanout fallback.
    ///   Feedback edges, plugin aux outputs and monitor input remain
    ///   outside this walk (declared exclusions — the live walk's
    ///   one-block-delayed and device-input paths have no offline
    ///   counterpart here).
    /// - At chunk end every detector source's accumulated taps are
    ///   re-published at chunk length, preserving the gate state the
    ///   pre-walk staging published.
    pub(crate) fn stage_sidechain_sources(&self, playhead: u64, frames: u32) {
        // The gate stores at most 4096 frames per publish; freeze chunks
        // are 1024 (`RENDER_BLOCK_FRAMES`), far below the cap. A larger
        // window publishes nothing, exactly as the per-source staging did.
        const MAX_PUBLISH_FRAMES: u32 = 4096;
        if frames == 0 || frames > MAX_PUBLISH_FRAMES || self.participants.is_empty() {
            return;
        }
        // One sub-chunk size for the whole walk: the smallest resolvable
        // participant work capacity, capped at the bus stage size when a
        // bus participates (its pre/post stages address at most that).
        let mut capacity = frames;
        let mut resolvable = false;
        for &participant_id in &self.participants {
            let Some(session) =
                crate::track_session::TrackSession::open(self.host, participant_id)
            else {
                continue;
            };
            let Some(runtime) = track_runtime::runtime(session.runtime()) else {
                continue;
            };
            let work_storage = runtime.work_storage();
            if work_storage.is_null() {
                continue;
            }
            let participant_capacity =
                unsafe { hirari_audio_buffer_storage_samples(work_storage) };
            if participant_capacity == 0 {
                continue;
            }
            resolvable = true;
            capacity = capacity.min(participant_capacity);
            if !self.state.bus_state(session.track()).is_null() {
                capacity = capacity.min(MAX_BUS_FRAMES as u32);
            }
        }
        let count = frames as usize;
        let mut taps: std::collections::HashMap<u32, ChunkTaps> = self
            .sidechain_sources
            .iter()
            .map(|&source_id| (source_id, ChunkTaps::new(count)))
            .collect();
        if !resolvable {
            for &source_id in &self.sidechain_sources {
                self.publish_silent_sidechain_source(source_id, frames);
            }
            return;
        }
        let mut offset = 0u32;
        while offset < frames {
            let sub = capacity.min(frames - offset).max(1);
            let sub_playhead = playhead + u64::from(offset);
            let at = offset as usize;
            let n = sub as usize;
            // Stage every participant before any fanout lands in its work
            // buffer: schedule this window's MIDI, clear the work buffer
            // and the bus stages, exactly as the live block head does.
            // Sessions never nest, so each participant is opened, staged
            // and dropped in turn.
            for &participant_id in &self.participants {
                let Some(session) =
                    crate::track_session::TrackSession::open(self.host, participant_id)
                else {
                    continue;
                };
                let Some(runtime) = track_runtime::runtime(session.runtime()) else {
                    continue;
                };
                runtime.set_sidechain_gate(self.state.sidechain);
                self.stage_track(
                    session.track(),
                    session.runtime(),
                    participant_id,
                    sub_playhead,
                    sub,
                );
                runtime.stage(sub, self.bpm_at(sub_playhead), true);
                let bus = self.state.bus_state(session.track());
                if !bus.is_null() {
                    unsafe { crate::bus_audio::hirari_bus_audio_clear(bus, sub) };
                }
            }
            // Walk in dependency order. A node's planes are copied out
            // before its session drops; the fanout then opens each
            // destination in turn and sums into it before its own step.
            let mut processed: std::collections::HashSet<u32> =
                std::collections::HashSet::new();
            for &participant_id in &self.participants {
                let is_source = taps.contains_key(&participant_id);
                let mut planes = NodePlanes::zero(n);
                let mut rendered = false;
                if let Some(session) =
                    crate::track_session::TrackSession::open(self.host, participant_id)
                {
                    if let Some(runtime) = track_runtime::runtime(session.runtime()) {
                        runtime.set_sidechain_gate(self.state.sidechain);
                        let bus = self.state.bus_state(session.track());
                        if !bus.is_null() {
                            if let Some(work) = runtime.work(sub) {
                                unsafe {
                                    hirari_bus_audio_read(bus, work.left, work.right, sub, false)
                                };
                            }
                        }
                        runtime.process_accumulated(sub, sub_playhead, false);
                        planes.source_delay_samples = runtime.delay_samples();
                        if !bus.is_null() {
                            if let Some(work) = runtime.work(sub) {
                                unsafe {
                                    hirari_bus_audio_replace_post(
                                        bus,
                                        work.left.cast_const(),
                                        work.right.cast_const(),
                                        sub,
                                    )
                                };
                            }
                        }
                        freeze_copy_tap(
                            runtime.work(sub),
                            &mut planes.work_left,
                            &mut planes.work_right,
                        );
                        freeze_copy_tap(
                            runtime.send_pre(sub),
                            &mut planes.send_pre_left,
                            &mut planes.send_pre_right,
                        );
                        freeze_copy_tap(
                            runtime.send_post(sub),
                            &mut planes.send_post_left,
                            &mut planes.send_post_right,
                        );
                        rendered = true;
                        if is_source {
                            if let Some(accumulated) = taps.get_mut(&participant_id) {
                                freeze_copy_tap(
                                    runtime.pre_insert(sub),
                                    &mut accumulated.pre_left[at..at + n],
                                    &mut accumulated.pre_right[at..at + n],
                                );
                                freeze_copy_tap(
                                    runtime.pre_fader(sub),
                                    &mut accumulated.post_left[at..at + n],
                                    &mut accumulated.post_right[at..at + n],
                                );
                                freeze_copy_tap(
                                    runtime.work(sub),
                                    &mut accumulated.fader_left[at..at + n],
                                    &mut accumulated.fader_right[at..at + n],
                                );
                                // Publish this sub-chunk now so a consumer
                                // source later in the walk reads this
                                // window's detector signal.
                                self.publish_sidechain_source(
                                    participant_id,
                                    sub,
                                    &accumulated.pre_left[at..at + n],
                                    &accumulated.pre_right[at..at + n],
                                    &accumulated.post_left[at..at + n],
                                    &accumulated.post_right[at..at + n],
                                    &accumulated.fader_left[at..at + n],
                                    &accumulated.fader_right[at..at + n],
                                );
                            }
                        }
                    }
                }
                if is_source && !rendered {
                    self.publish_silent_sidechain_source(participant_id, sub);
                }
                processed.insert(participant_id);
                if rendered {
                    self.fan_out_frozen_node(participant_id, &planes, sub, &processed);
                }
            }
            offset += sub;
        }
        for (&source_id, accumulated) in &taps {
            self.publish_sidechain_source(
                source_id,
                frames,
                &accumulated.pre_left,
                &accumulated.pre_right,
                &accumulated.post_left,
                &accumulated.post_right,
                &accumulated.fader_left,
                &accumulated.fader_right,
            );
        }
    }

    /// Sums one processed participant's routed/sent contributions into
    /// the participants that walk after it this sub-chunk. Destinations
    /// already walked (including the source itself and cycle back-edges)
    /// are skipped: in the live walk their fanout lands after their own
    /// step and is cleared unread at the next block.
    fn fan_out_frozen_node(
        &self,
        source_id: u32,
        planes: &NodePlanes,
        frames: u32,
        processed: &std::collections::HashSet<u32>,
    ) {
        let Some(edges) = self.outbound.get(&source_id) else {
            return;
        };
        for edge in edges {
            if processed.contains(&edge.destination)
                || !edge.gain.is_finite()
                || edge.gain <= 0.0
            {
                continue;
            }
            let (source_left, source_right) = match edge.send_pre_fader {
                None => (&planes.work_left, &planes.work_right),
                Some(true) => (&planes.send_pre_left, &planes.send_pre_right),
                Some(false) => (&planes.send_post_left, &planes.send_post_right),
            };
            let Some(session) =
                crate::track_session::TrackSession::open(self.host, edge.destination)
            else {
                continue;
            };
            let Some(runtime) = track_runtime::runtime(session.runtime()) else {
                continue;
            };
            let bus = self.state.bus_state(session.track());
            if !bus.is_null() {
                // Bus destinations accumulate into the pre-FX stage the
                // destination step reads over its work buffer — routes
                // and sends alike, as the live fanout does. Sends with a
                // freeze-local kernel first run through it (delayed tap
                // at unity gain, gain already applied inside the kernel,
                // exactly as the live fanout's scratch path); a kernel
                // that refuses the block falls back to the direct sum.
                let compensated = if edge.send_pre_fader.is_some() {
                    self.send_pdc_kernels
                        .get(&(source_id, edge.destination))
                        .and_then(|kernel| {
                            let count = frames as usize;
                            let mut delayed_left = vec![0.0; count];
                            let mut delayed_right = vec![0.0; count];
                            let processed = unsafe {
                                crate::routing_graph_pdc::hirari_send_pdc_process(
                                    kernel.handle,
                                    source_left.as_ptr(),
                                    source_right.as_ptr(),
                                    delayed_left.as_mut_ptr(),
                                    delayed_right.as_mut_ptr(),
                                    frames,
                                    planes.source_delay_samples,
                                    edge.gain,
                                )
                            };
                            processed.then(|| {
                                unsafe {
                                    hirari_bus_audio_accumulate(
                                        bus,
                                        delayed_left.as_ptr(),
                                        delayed_right.as_ptr(),
                                        frames,
                                        1.0,
                                    )
                                }
                            })
                        })
                        .is_some()
                } else {
                    false
                };
                if !compensated {
                    unsafe {
                        hirari_bus_audio_accumulate(
                            bus,
                            source_left.as_ptr(),
                            source_right.as_ptr(),
                            frames,
                            edge.gain,
                        )
                    };
                }
            } else if edge.send_pre_fader.is_none() {
                // A route into a non-bus destination sums into the work
                // buffer its step is about to render (regions add on
                // top, inserts/fader then apply). A send into a non-bus
                // destination is dropped, mirroring the live kernel.
                if let Some(work) = runtime.work(frames) {
                    let count = frames as usize;
                    let dest_left =
                        unsafe { slice::from_raw_parts_mut(work.left, count) };
                    let dest_right =
                        unsafe { slice::from_raw_parts_mut(work.right, count) };
                    freeze_sum_into(dest_left, dest_right, source_left, source_right, edge.gain);
                }
            }
        }
    }

    fn publish_sidechain_source(
        &self,
        source_id: u32,
        frames: u32,
        pre_left: &[f32],
        pre_right: &[f32],
        post_left: &[f32],
        post_right: &[f32],
        fader_left: &[f32],
        fader_right: &[f32],
    ) {
        unsafe {
            hirari_sidechain_engine_publish_source(
                self.state.sidechain,
                source_id,
                pre_left.as_ptr(),
                pre_right.as_ptr(),
                post_left.as_ptr(),
                post_right.as_ptr(),
                fader_left.as_ptr(),
                fader_right.as_ptr(),
                frames,
                self.sample_rate as u32,
                self.sidechain_generation(),
            )
        };
    }

    fn publish_silent_sidechain_source(&self, source_id: u32, frames: u32) {
        let silent = vec![0.0f32; frames as usize];
        self.publish_sidechain_source(
            source_id,
            frames,
            &silent,
            &silent,
            &silent,
            &silent,
            &silent,
            &silent,
        );
    }

}

/// Copies one runtime tap into owned planes (the common window only).
fn freeze_copy_tap(tap: Option<crate::track_runtime::Tap>, left: &mut [f32], right: &mut [f32]) {
    if let Some(tap) = tap {
        let count = left.len().min(right.len());
        unsafe {
            ptr::copy_nonoverlapping(tap.left, left.as_mut_ptr(), count);
            ptr::copy_nonoverlapping(tap.right, right.as_mut_ptr(), count);
        }
    }
}

/// Sums `source * gain` into the destination planes, sanitizing
/// non-finite source samples to silence (the bus accumulate kernel's
/// rule) so a corrupt plane can never poison the destination block.
fn freeze_sum_into(
    dest_left: &mut [f32],
    dest_right: &mut [f32],
    source_left: &[f32],
    source_right: &[f32],
    gain: f32,
) {
    if !gain.is_finite() {
        return;
    }
    let frames = dest_left
        .len()
        .min(dest_right.len())
        .min(source_left.len())
        .min(source_right.len());
    for index in 0..frames {
        if source_left[index].is_finite() {
            dest_left[index] += source_left[index] * gain;
        }
        if source_right[index].is_finite() {
            dest_right[index] += source_right[index] * gain;
        }
    }
}

#[cfg(test)]
mod freeze_sidechain_order_tests {
    use super::{dependency_order, sidechain_render_order};
    use std::collections::HashMap;

    fn edges(pairs: &[(u32, &[u32])]) -> HashMap<u32, Vec<u32>> {
        pairs
            .iter()
            .map(|(dest, sources)| (*dest, sources.to_vec()))
            .collect()
    }

    #[test]
    fn deepest_sources_render_first() {
        // target <- a <- b: b must publish before a's chain reads it.
        let order = sidechain_render_order(
            &[10, 20],
            &edges(&[(1, &[10]), (10, &[20]), (20, &[])]),
            1,
        );
        assert_eq!(order, vec![20, 10]);
    }

    #[test]
    fn shared_sources_render_once_before_every_consumer() {
        // Diamond: target <- a, target <- b, a <- c, b <- c.
        let order = sidechain_render_order(
            &[10, 20, 30],
            &edges(&[(1, &[10, 20]), (10, &[30]), (20, &[30]), (30, &[])]),
            1,
        );
        assert_eq!(order.len(), 3);
        assert_eq!(order[0], 30, "the shared source renders first");
        assert!(order.contains(&10) && order.contains(&20));
    }

    #[test]
    fn cycles_fall_back_to_discovery_order_without_dropping_sources() {
        // Registration rejects cycles, but a gate-only manual link could
        // form one: nothing is ready, so both survive in discovery order.
        let order = sidechain_render_order(&[10, 20], &edges(&[(1, &[10]), (10, &[20]), (20, &[10])]), 1);
        assert_eq!(order, vec![10, 20]);
    }

    #[test]
    fn no_links_render_nothing() {
        assert!(sidechain_render_order(&[], &edges(&[(1, &[])]), 1).is_empty());
    }

    #[test]
    fn routed_contributors_render_before_the_source_they_feed() {
        // Participant walk: feeder <- mid <- source, each feeding the next.
        let order = dependency_order(
            &[10, 20, 30],
            &edges(&[(10, &[20]), (20, &[30]), (30, &[])]),
            &[],
        );
        assert_eq!(order, vec![30, 20, 10]);
    }

    #[test]
    fn routed_cycles_fall_back_to_discovery_order_without_dropping_nodes() {
        // bus_a <-> bus_b sends: neither is ready first, both survive in
        // discovery order (the walk is bounded by the visited set).
        let order = dependency_order(
            &[10, 20],
            &edges(&[(10, &[20]), (20, &[10])]),
            &[],
        );
        assert_eq!(order, vec![10, 20]);
    }

    #[test]
    fn detector_and_routed_edges_compose_in_one_order() {
        // source(10) reads detector 20 and routed feeder 30; 20 is fed
        // by routed 30 too. Everything upstream of 10 renders first.
        let order = dependency_order(
            &[10, 20, 30],
            &edges(&[(10, &[20, 30]), (20, &[30]), (30, &[])]),
            &[],
        );
        assert_eq!(order, vec![30, 20, 10]);
    }
}

#[cfg(test)]
mod freeze_send_pdc_seed_tests {
    use super::{delay_samples_from_normalized, manual_delay_at_render_start};
    use crate::track_automation_store::{
        hirari_track_automation_store_create, hirari_track_automation_store_destroy,
        hirari_track_automation_store_hint, hirari_track_automation_store_set_points,
        AutomationPoint, KIND_TRACK_DELAY,
    };

    /// A real automation store carrying `points` on the delay lane.
    /// The caller destroys it with [`destroy_store`].
    fn store_with_delay_lane(points: &[(f64, f32)]) -> *mut std::ffi::c_void {
        let store = hirari_track_automation_store_create();
        assert!(!store.is_null());
        let lane: Vec<AutomationPoint> = points
            .iter()
            .map(|&(time, value)| AutomationPoint {
                time,
                value,
                curve: 0.0,
            })
            .collect();
        unsafe {
            hirari_track_automation_store_set_points(
                store,
                KIND_TRACK_DELAY,
                lane.as_ptr(),
                lane.len(),
            )
        };
        store
    }

    fn destroy_store(store: *mut std::ffi::c_void) {
        unsafe { hirari_track_automation_store_destroy(store) };
    }

    /// The normalized lane value that maps to exactly `samples` manual
    /// delay samples under `delay_samples_from_normalized` (an exact
    /// binary fraction for the small counts used here).
    fn normalized(samples: u32) -> f32 {
        samples as f32 / 8192.0
    }

    #[test]
    fn render_start_delay_uses_lane_value_at_zero_not_the_live_atomic() {
        // Lane: 3 samples at position 0, 11 samples by sample 8192. The
        // live atomic at freeze-build time holds the value at the current
        // playhead (11 here); the seed must use the position-0 value (3),
        // which is what the first freeze sub-chunk's fanout will pass.
        let store = store_with_delay_lane(&[(0.0, normalized(3)), (8192.0, normalized(11))]);
        // The live hint cursor must not move: seeding evaluates with a
        // local cursor, never the store's.
        let hint = unsafe { hirari_track_automation_store_hint(store, KIND_TRACK_DELAY) };
        assert!(!hint.is_null());
        unsafe { *hint = 1 };
        let at_start = manual_delay_at_render_start(11, store);
        let live_hint_after = unsafe { *hint };
        destroy_store(store);
        assert_eq!(at_start, 3, "seed delay is the lane value at position 0");
        assert_eq!(live_hint_after, 1, "seeding must not move the live hint");
    }

    #[test]
    fn render_start_delay_holds_first_point_before_the_lane_starts() {
        // A lane whose first point sits after 0 evaluates at 0 to that
        // first value — exactly what update_delay_automation(0) stores
        // on the first freeze block.
        let store = store_with_delay_lane(&[(1000.0, normalized(5)), (2000.0, normalized(9))]);
        let at_start = manual_delay_at_render_start(9, store);
        destroy_store(store);
        assert_eq!(at_start, 5);
    }

    #[test]
    fn render_start_delay_without_a_lane_is_the_base_delay_unchanged() {
        // No-automation case: the seed read is byte-identical to the old
        // live-atomic read, for an empty lane and for a missing store.
        let store = hirari_track_automation_store_create();
        assert!(!store.is_null());
        let from_empty_lane = manual_delay_at_render_start(7, store);
        destroy_store(store);
        assert_eq!(from_empty_lane, 7);
        assert_eq!(
            manual_delay_at_render_start(7, std::ptr::null_mut()),
            7,
            "a missing automation store falls back to the base delay"
        );
    }

    #[test]
    fn normalized_delay_mapping_matches_the_runtime_scaling() {
        assert_eq!(delay_samples_from_normalized(0.0), 0);
        assert_eq!(delay_samples_from_normalized(normalized(3)), 3);
        assert_eq!(delay_samples_from_normalized(1.0), 8192);
        assert_eq!(delay_samples_from_normalized(2.0), 8192, "clamped above 1");
        assert_eq!(delay_samples_from_normalized(-1.0), 0, "clamped below 0");
    }

    /// Processes one block through a send-PDC kernel and returns its
    /// output planes (mirrors the freeze fanout's kernel call).
    fn process_block(
        handle: *mut std::ffi::c_void,
        input_left: &[f32],
        input_right: &[f32],
        additional_delay: u32,
    ) -> (Vec<f32>, Vec<f32>) {
        let mut output_left = vec![0.0; input_left.len()];
        let mut output_right = vec![0.0; input_right.len()];
        assert!(unsafe {
            crate::routing_graph_pdc::hirari_send_pdc_process(
                handle,
                input_left.as_ptr(),
                input_right.as_ptr(),
                output_left.as_mut_ptr(),
                output_right.as_mut_ptr(),
                input_left.len() as u32,
                additional_delay,
                1.0,
            )
        });
        (output_left, output_right)
    }

    #[test]
    fn first_freeze_sub_chunk_runs_settled_when_live_delay_moved_since_zero() {
        // Round-34 P3-8: the source's delay lane reads 11 samples at the
        // live playhead but 3 at render position 0. Seeding the
        // freeze-local kernel with the render-start manual delay (3)
        // settles it at requested 5 + 3 = 8, so the first sub-chunk —
        // whose fanout passes the post-process position-0 delay (3) —
        // runs with no crossfade and sample-equals a settled reference.
        let store = store_with_delay_lane(&[(0.0, normalized(3)), (8192.0, normalized(11))]);
        let manual_at_start = manual_delay_at_render_start(11, store);
        destroy_store(store);
        assert_eq!(manual_at_start, 3);

        let input_left: Vec<f32> = (0..64).map(|t| t as f32 * 0.01 - 0.3).collect();
        let input_right: Vec<f32> = (0..64).map(|t| 0.25 - t as f32 * 0.005).collect();

        // Reference: a kernel seeded settled at the same render-start
        // total, driven with the same first-block additional delay.
        let reference = crate::routing_graph_pdc::hirari_send_pdc_create();
        assert!(!reference.is_null());
        unsafe {
            crate::routing_graph_pdc::send_pdc_seed_settled(reference, 5, manual_at_start);
        }
        let (expected_left, expected_right) =
            process_block(reference, &input_left, &input_right, manual_at_start);
        // The settled reference is the plain 8-sample delay: silence
        // before sample 8, no dry crossfade leak in the head.
        for t in 0..64 {
            let expected = if t >= 8 { input_left[t - 8] } else { 0.0 };
            assert_eq!(expected_left[t], expected, "reference left at {t}");
            assert_eq!(
                expected_right[t],
                if t >= 8 { input_right[t - 8] } else { 0.0 },
                "reference right at {t}"
            );
        }
        unsafe { crate::routing_graph_pdc::hirari_send_pdc_destroy(reference) };

        // The freeze seed under test: same settle, then the first
        // sub-chunk exactly as the fanout drives it (additional delay =
        // the source's post-process delay at position 0).
        let seeded = crate::routing_graph_pdc::hirari_send_pdc_create();
        assert!(!seeded.is_null());
        unsafe {
            crate::routing_graph_pdc::send_pdc_seed_settled(seeded, 5, manual_at_start);
        }
        let snapshot_before = unsafe {
            crate::routing_graph_pdc::send_pdc_kernel_snapshot(seeded)
        }
        .expect("fresh kernel snapshot");
        assert_eq!(snapshot_before.active, 8, "seeded active == requested total");
        assert_eq!(snapshot_before.previous, 8);
        assert_eq!(snapshot_before.transition_remaining, 0);

        let (left, right) = process_block(seeded, &input_left, &input_right, manual_at_start);
        assert_eq!(left, expected_left, "first sub-chunk equals the settled reference");
        assert_eq!(right, expected_right);
        let snapshot_after = unsafe {
            crate::routing_graph_pdc::send_pdc_kernel_snapshot(seeded)
        }
        .expect("kernel snapshot after the first block");
        assert_eq!(snapshot_after.active, 8, "no transition was triggered");
        assert_eq!(snapshot_after.previous, 8);
        assert_eq!(snapshot_after.transition_remaining, 0);
        unsafe { crate::routing_graph_pdc::hirari_send_pdc_destroy(seeded) };

        // Contrast: the old build-time atomic seed (11) settles at 16, so
        // the same first sub-chunk (additional 3, total 8) would see
        // requested != active and run the spurious 64-sample crossfade —
        // its head differs from the settled reference. This pins why the
        // render-start value matters, not just that settled kernels work.
        let stale = crate::routing_graph_pdc::hirari_send_pdc_create();
        assert!(!stale.is_null());
        unsafe { crate::routing_graph_pdc::send_pdc_seed_settled(stale, 5, 11) };
        // A 32-sample head keeps the 64-sample crossfade still in flight
        // when the snapshot is taken.
        let (stale_left, _) = process_block(
            stale,
            &input_left[..32],
            &input_right[..32],
            manual_at_start,
        );
        let stale_snapshot = unsafe {
            crate::routing_graph_pdc::send_pdc_kernel_snapshot(stale)
        }
        .expect("kernel snapshot after the stale-seeded block");
        assert_ne!(snapshot_after.active, stale_snapshot.previous);
        assert_eq!(stale_snapshot.previous, 16, "stale seed settled at the live total");
        assert_eq!(stale_snapshot.active, 8, "first block retargets to the render total");
        assert!(
            stale_snapshot.transition_remaining > 0,
            "the stale seed leaves a crossfade running at the head"
        );
        assert_ne!(
            stale_left.as_slice(),
            &expected_left[..32],
            "the stale-seeded head is not the settled output"
        );
        unsafe { crate::routing_graph_pdc::hirari_send_pdc_destroy(stale) };
    }
}

#[cfg(test)]
mod volta_stage_filter_tests {
    use super::*;

    #[test]
    fn stage_note_suppresses_volta_notes_on_the_wrong_pass() {
        // Batch 587: block-level proof of the batch-585 filter —
        // inside a published repeat section, volta-2 notes are
        // suppressed on the first pass and volta-1 notes on the
        // latched repeat pass; outside the section they play.
        // Notes address an unmapped track, so staging takes the
        // preview-voice branch and lands in the block MIDI buffer.
        let raw = unsafe { hirari_engine_block_create(HirariEngineBlockHandles::default()) };
        assert!(!raw.is_null(), "block state must be created");
        let state_ptr = raw.cast::<EngineBlockState>();
        let starts = [4_000u64];
        let ends = [8_000u64];
        let stored = unsafe {
            hirari_engine_block_set_repeat_sections(raw, starts.as_ptr(), ends.as_ptr(), 1)
        };
        assert_eq!(stored, 1);
        let note = |volta: u8, start_sample: u64| ScheduledMidiNoteFfi {
            track_id: 99,
            pitch: 60,
            velocity: 100,
            midi_channel: 0,
            articulation_id: 0,
            start_sample,
            length_samples: 480,
            probability: 100,
            region_id: 0,
            volta,
        };
        let mut stage = MidiStage {
            state: state_ptr,
            view: View::default(),
            sample_rate: 48_000.0,
            playhead: 4_000,
        };
        let ctx = std::ptr::from_mut(&mut stage).cast::<std::ffi::c_void>();
        let events = |raw: *mut std::ffi::c_void| unsafe {
            hirari_midi_buffer_event_count((*raw.cast::<EngineBlockState>()).block_midi)
        };
        // First pass (latch clear): volta 2 suppressed, volta 1 plays.
        unsafe { stage_note(ctx, &note(2, 6_000), 0, 0) };
        assert_eq!(events(raw), 0, "volta 2 must not stage on the first pass");
        unsafe { stage_note(ctx, &note(1, 6_000), 0, 0) };
        assert_eq!(events(raw), 1, "volta 1 stages on the first pass");
        // Repeat pass (latch set, as after the jump): volta 1
        // suppressed, volta 2 plays.
        unsafe { (*state_ptr).repeat_latched[0].store(true, Ordering::Release) };
        unsafe { stage_note(ctx, &note(1, 6_000), 0, 0) };
        assert_eq!(events(raw), 1, "volta 1 must not stage on the repeat pass");
        unsafe { stage_note(ctx, &note(2, 6_000), 0, 0) };
        assert_eq!(events(raw), 2, "volta 2 stages on the repeat pass");
        // Outside the section both endings always play.
        unsafe { stage_note(ctx, &note(1, 9_000), 0, 0) };
        assert_eq!(events(raw), 3, "outside-section notes are never suppressed");
        unsafe { stage_note(ctx, &note(0, 6_000), 0, 0) };
        assert_eq!(events(raw), 4, "plain notes always play");

        unsafe { hirari_engine_block_destroy(raw) };
    }
}

#[path = "engine_block_midi.rs"]
mod block_midi;

#[path = "engine_block_ffi.rs"]
mod block_ffi;
pub use block_ffi::*;

#[path = "engine_block_state_impl.rs"]
mod state_impl;
#[allow(unused_imports)]
pub(crate) use state_impl::*;
