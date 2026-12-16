// Tempo and time-signature editing.
//
// The map, the undo history and the diagnostic ring these operations touch are
// all Rust-owned. They used to live in the C++ engine, which forwarded every
// one of them straight back through cxx and the AudioEngine shims, so an edit
// left Rust only to re-enter the same Rust objects. The engine now hands Rust
// the three addresses it already holds and the work stays here.
//
// Every check, threshold, conversion, history label and failure path below is
// the one the C++ body used, in the same order: an edit rejected before is
// rejected now, and an accepted one lands in the same history entry under the
// same name.

use crate::log_buffer::hirari_log_buffer_post;
use crate::tempo::{
    hirari_tempo_map_add_tempo, hirari_tempo_map_add_time_signature, hirari_tempo_map_beats_to_samples,
    hirari_tempo_map_clear, hirari_tempo_map_clear_time_signatures, hirari_tempo_map_copy_events,
    hirari_tempo_map_copy_signatures, hirari_tempo_map_get_current_bpm, hirari_tempo_map_get_event_at,
    hirari_tempo_map_get_event_count, hirari_tempo_map_get_signature_at,
    hirari_tempo_map_get_signature_count, hirari_tempo_map_remove_tempo,
    hirari_tempo_map_remove_time_signature, hirari_tempo_map_replace_events_at_beats,
    hirari_tempo_map_samples_to_beats, hirari_tempo_map_set_current_bpm,
};
use crate::undo_transaction::{
    hirari_undo_manager_discard_native_callback, hirari_undo_manager_invoke_native_callback,
    hirari_undo_manager_record_with_entry_id, hirari_undo_manager_register_native_callback,
    hirari_undo_manager_timestamp_ms,
};

/// Packed tempo event, laid out as `src/core/rust_ffi.hpp` declares
/// `HirariTempoEvent`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TempoEvent {
    sample_pos: u64,
    bpm: f64,
    ramp: bool,
    world_beats: f64,
}

/// Packed time-signature event, laid out as `HirariTimeSignatureEvent`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SignatureEvent {
    sample_pos: u64,
    numerator: u8,
    denominator: u8,
    beat: f64,
}

// rust_ffi.hpp asserts these same two sizes against its own structs. If the
// halves ever disagreed, every field after the first would be read from the
// wrong offset, so both are pinned here as well.
const _: () = {
    assert!(std::mem::size_of::<TempoEvent>() == 32);
    assert!(std::mem::size_of::<SignatureEvent>() == 24);
};

/// The three Rust-owned objects an edit needs, addressed once per call.
#[derive(Clone, Copy)]
struct EditHandles {
    tempo: *mut std::ffi::c_void,
    undo: *mut std::ffi::c_void,
    log: *const std::ffi::c_void,
    sample_rate: f64,
}

/// The count/copy snapshot dance the C++ `readTempoSnapshot` helper ran: a
/// writer racing the read can report more entries than the vector was sized
/// for, so the copy is retried at the larger size rather than truncating.
fn read_events(tempo: *mut std::ffi::c_void) -> Vec<TempoEvent> {
    let mut events = vec![TempoEvent::default(); unsafe {
        hirari_tempo_map_get_event_count(tempo)
    }];
    loop {
        let output = if events.is_empty() {
            std::ptr::null_mut()
        } else {
            events.as_mut_ptr().cast()
        };
        let count = unsafe { hirari_tempo_map_copy_events(tempo, output, events.len()) };
        if count <= events.len() {
            events.truncate(count);
            return events;
        }
        events.resize(count, TempoEvent::default());
    }
}

/// The signature half of the same snapshot dance.
fn read_signatures(tempo: *mut std::ffi::c_void) -> Vec<SignatureEvent> {
    let mut events = vec![SignatureEvent::default(); unsafe {
        hirari_tempo_map_get_signature_count(tempo)
    }];
    loop {
        let output = if events.is_empty() {
            std::ptr::null_mut()
        } else {
            events.as_mut_ptr().cast()
        };
        let count = unsafe { hirari_tempo_map_copy_signatures(tempo, output, events.len()) };
        if count <= events.len() {
            events.truncate(count);
            return events;
        }
        events.resize(count, SignatureEvent::default());
    }
}

/// The event sitting at `sample_pos`, or nothing -- the shape of the C++
/// `readTempoEventAt` helper.
fn event_at(tempo: *mut std::ffi::c_void, sample_pos: u64) -> Option<TempoEvent> {
    let mut event = TempoEvent::default();
    let found = unsafe {
        hirari_tempo_map_get_event_at(tempo, sample_pos, (&mut event as *mut TempoEvent).cast())
    };
    found.then_some(event)
}

/// The signature sitting at `beat`, or nothing -- `readTempoSignatureAt`.
fn signature_at(tempo: *mut std::ffi::c_void, beat: f64) -> Option<SignatureEvent> {
    let mut event = SignatureEvent::default();
    let found = unsafe {
        hirari_tempo_map_get_signature_at(tempo, beat, (&mut event as *mut SignatureEvent).cast())
    };
    found.then_some(event)
}

#[inline]
fn beats_to_samples(h: EditHandles, beat: f64) -> u64 {
    unsafe { hirari_tempo_map_beats_to_samples(h.tempo, beat, h.sample_rate) }
}

#[inline]
fn samples_to_beats(h: EditHandles, sample_pos: u64) -> f64 {
    unsafe { hirari_tempo_map_samples_to_beats(h.tempo, sample_pos, h.sample_rate) }
}

/// Replaces the whole event list by beat position. An empty list cannot be
/// written -- the map keeps at least the default event -- so it is refused
/// before the FFI is touched, as the C++ guard did.
fn replace_events(h: EditHandles, events: &[TempoEvent]) -> bool {
    !events.is_empty()
        && unsafe {
            hirari_tempo_map_replace_events_at_beats(
                h.tempo,
                events.as_ptr().cast(),
                events.len(),
                replay_sample_rate(h),
            )
        }
}

/// The rate anchors are authored in RIGHT NOW (the map's recorded
/// rate after any rescale), for history replay: handles captured at
/// record time carry the then-device rate, but a sample-rate switch
/// since then rescaled the map, so replaying captured coordinates
/// verbatim would re-apply at stale positions AND re-poison the
/// recorded rate via the mutators' rate store (round-21 audit).
/// Falls back to the captured rate when the map reports none.
pub(crate) fn replay_sample_rate(h: EditHandles) -> f64 {
    crate::tempo::recorded_sample_rate(h.tempo).unwrap_or(h.sample_rate)
}

pub(crate) fn convert_replay_sample(sample: u64, from_rate: f64, to_rate: f64) -> u64 {
    if !from_rate.is_finite()
        || from_rate <= 0.0
        || !to_rate.is_finite()
        || to_rate <= 0.0
        || from_rate == to_rate
    {
        return sample;
    }
    (sample as f64 * to_rate / from_rate).round() as u64
}

/// The lambda registered with the history by both time-signature operations:
/// re-add the recorded signature, or drop whatever sits at that beat when the
/// recorded state was "none". The setter alone spares beat zero, where the
/// always-present default signature was never removed.
fn apply_signature(h: EditHandles, beat: f64, event: Option<SignatureEvent>) {
    let rate = replay_sample_rate(h);
    match event {
        Some(event) => unsafe {
            hirari_tempo_map_add_time_signature(
                h.tempo,
                beat,
                event.numerator,
                event.denominator,
                rate,
            );
        },
        None if beat > 0.0 => {
            let _ = unsafe { hirari_tempo_map_remove_time_signature(h.tempo, beat, rate) };
        }
        None => {}
    }
}

/// The lambda behind every tempo-event history entry: put the event back, and
/// when it belongs at the very start of the map, move the displayed BPM with
/// it; with no recorded event, drop whatever sits at that position.
fn apply_tempo_event(h: EditHandles, sample: u64, event: Option<TempoEvent>) {
    let rate = replay_sample_rate(h);
    let sample = convert_replay_sample(sample, h.sample_rate, rate);
    match event {
        Some(event) => {
            unsafe {
                hirari_tempo_map_add_tempo(h.tempo, sample, event.bpm, rate, event.ramp);
            }
            if sample == 0 {
                unsafe { hirari_tempo_map_set_current_bpm(h.tempo, event.bpm as f32) };
            }
        }
        None => {
            unsafe {
                hirari_tempo_map_remove_tempo(h.tempo, sample, rate);
            }
        }
    }
}

/// Undo/redo body of a move: lift the event out of whichever end the direction
/// is leaving and set it down at the other, so a redo travels forward and an
/// undo travels back.
fn apply_tempo_move(h: EditHandles, from: u64, to: u64, forward: bool) {
    let rate = replay_sample_rate(h);
    let from = convert_replay_sample(from, h.sample_rate, rate);
    let to = convert_replay_sample(to, h.sample_rate, rate);
    let remove_sample = if forward { from } else { to };
    let Some(event) = event_at(h.tempo, remove_sample) else {
        return;
    };
    unsafe {
        hirari_tempo_map_remove_tempo(h.tempo, remove_sample, rate);
    }
    let add_sample = if forward { to } else { from };
    unsafe {
        hirari_tempo_map_add_tempo(h.tempo, add_sample, event.bpm, rate, event.ramp);
    }
}

/// Undo body of `set_tempo_at`: restore the event that sat at the playhead
/// (or drop the one the edit added), then put the displayed BPM back --
/// unconditionally, as the original body did, and sparing position zero on
/// the removal arm. Replay converts the captured sample and passes the
/// replay rate, like [`apply_tempo_event`], so an entry recorded before a
/// sample-rate switch re-applies at the rescaled position and cannot
/// re-poison the map's recorded rate through the mutator's rate store.
fn apply_set_tempo_undo(
    h: EditHandles,
    sample: u64,
    before_event: Option<TempoEvent>,
    before_tempo: f32,
) {
    let rate = replay_sample_rate(h);
    let sample = convert_replay_sample(sample, h.sample_rate, rate);
    match before_event {
        Some(event) => unsafe {
            hirari_tempo_map_add_tempo(h.tempo, sample, event.bpm, rate, event.ramp);
        },
        None if sample != 0 => {
            let _ = unsafe { hirari_tempo_map_remove_tempo(h.tempo, sample, rate) };
        }
        None => {}
    }
    unsafe { hirari_tempo_map_set_current_bpm(h.tempo, before_tempo) };
}

/// Redo body of `set_tempo_at`: rewrite the edited event at the playhead and
/// move the displayed BPM with it, at replay-converted coordinates (see
/// [`apply_set_tempo_undo`]).
fn apply_set_tempo_redo(h: EditHandles, sample: u64, bpm: f32) {
    let rate = replay_sample_rate(h);
    let sample = convert_replay_sample(sample, h.sample_rate, rate);
    unsafe {
        hirari_tempo_map_add_tempo(h.tempo, sample, f64::from(bpm), rate, false);
        hirari_tempo_map_set_current_bpm(h.tempo, bpm);
    }
}

/// Shared body of both halves of a transition's history entry: write the list,
/// then follow it with the displayed BPM taken from its first event. A refused
/// write means nothing moves at all.
fn apply_tempo_transition(h: EditHandles, events: &[TempoEvent]) {
    if !replace_events(h, events) {
        return;
    }
    if let Some(front) = events.first() {
        unsafe { hirari_tempo_map_set_current_bpm(h.tempo, front.bpm as f32) };
    }
}

/// Hands a callback to the history the way the C++ facade's `registerCallback`
/// did: boxed, passed by address, and released again if the history did not
/// take it. The returned id is what later invokes or discards it.
fn register_callback(h: EditHandles, callback: impl Fn() + 'static) -> u64 {
    let context = Box::into_raw(Box::new(Box::new(callback) as Box<dyn Fn()>))
        as *mut std::ffi::c_void;
    let id = unsafe {
        hirari_undo_manager_register_native_callback(
            h.undo,
            context,
            Some(invoke_callback),
            Some(destroy_callback),
        )
    };
    if id == 0 {
        unsafe { drop(Box::from_raw(context.cast::<Box<dyn Fn()>>())) };
    }
    id
}

unsafe extern "C" fn invoke_callback(context: *mut std::ffi::c_void) {
    // The C++ facade caught every exception crossing this boundary ("Never
    // unwind across the Rust ABI"); a panic leaving `extern "C"` aborts the
    // process instead, so it is caught here for the same reason -- a failing
    // undo callback must not take the engine down with it.
    let callback = unsafe { &*context.cast::<Box<dyn Fn()>>() };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(callback));
}

unsafe extern "C" fn destroy_callback(context: *mut std::ffi::c_void) {
    unsafe { drop(Box::from_raw(context.cast::<Box<dyn Fn()>>())) };
}

fn discard_callback(h: EditHandles, id: u64) {
    if id != 0 {
        unsafe { hirari_undo_manager_discard_native_callback(h.undo, id) };
    }
}

fn record(h: EditHandles, name: &str, undo_id: u64, redo_id: u64, coalesce: bool) -> bool {
    record_with_entry_id(h, name, undo_id, redo_id, coalesce, std::ptr::null_mut())
}

fn record_with_entry_id(
    h: EditHandles,
    name: &str,
    undo_id: u64,
    redo_id: u64,
    coalesce: bool,
    entry_id: *mut u64,
) -> bool {
    unsafe {
        hirari_undo_manager_record_with_entry_id(
            h.undo,
            name.as_ptr(),
            name.len(),
            undo_id,
            redo_id,
            hirari_undo_manager_timestamp_ms(),
            coalesce,
            entry_id,
        )
    }
}

/// The facade's `performAction`: register both sides, run the redo now (the
/// edit is applied by this call, not by its caller), record the pair with
/// coalescing on, and only then log it. Any failure discards both ids and
/// leaves nothing registered and nothing recorded, as before.
fn perform_action(
    h: EditHandles,
    name: String,
    undo: impl Fn() + 'static,
    redo: impl Fn() + 'static,
) {
    let undo_id = register_callback(h, undo);
    let redo_id = register_callback(h, redo);
    if undo_id == 0
        || redo_id == 0
        || !unsafe { hirari_undo_manager_invoke_native_callback(h.undo, redo_id) }
        || !record(h, &name, undo_id, redo_id, true)
    {
        discard_callback(h, undo_id);
        discard_callback(h, redo_id);
        return;
    }
    post_action_log(h, "UNDO | PERFORMED | ", &name);
}

/// The facade's `recordAppliedAction`: for an edit the caller already made, so
/// nothing is invoked here -- the pair is recorded (coalescing off unless the
/// caller asked for it) and logged.
fn record_applied_action(
    h: EditHandles,
    name: String,
    undo: impl Fn() + 'static,
    redo: impl Fn() + 'static,
    coalesce: bool,
) -> bool {
    record_applied_action_with_entry_id(h, name, undo, redo, coalesce).is_ok()
}

fn record_applied_action_with_entry_id(
    h: EditHandles,
    name: String,
    undo: impl Fn() + 'static,
    redo: impl Fn() + 'static,
    coalesce: bool,
) -> Result<Option<u64>, ()> {
    let undo_id = register_callback(h, undo);
    let redo_id = register_callback(h, redo);
    if undo_id == 0 || redo_id == 0 {
        discard_callback(h, undo_id);
        discard_callback(h, redo_id);
        return Err(());
    }
    let mut entry_id = 0;
    if !record_with_entry_id(h, &name, undo_id, redo_id, coalesce, &mut entry_id) {
        discard_callback(h, undo_id);
        discard_callback(h, redo_id);
        return Err(());
    }
    post_action_log(h, "UNDO | RECORDED | ", &name);
    Ok((entry_id != 0).then_some(entry_id))
}

/// The facade's `postActionLog`: prefix and name, clipped to the ring's
/// 95-byte text field, posted at component 0xA001 at the same level. The clip
/// is by byte count, as C++ `substr` was; the raw pointer keeps a cut that
/// lands mid-character from panicking here.
fn post_action_log(h: EditHandles, prefix: &str, name: &str) {
    let mut message = String::with_capacity(prefix.len() + name.len());
    message.push_str(prefix);
    message.push_str(name);
    let length = message.len().min(95);
    unsafe { hirari_log_buffer_post(h.log, 0, 0xA001, message.as_ptr(), length) };
}

/// `recordAppliedAction` for an edit whose state lives outside the tempo
/// controls: the same history and log handles, coalescing off, and the same
/// `UNDO | RECORDED |` diagnostics line.
pub(crate) fn record_external_action(
    undo: *mut std::ffi::c_void,
    log: *const std::ffi::c_void,
    name: &str,
    undo_callback: impl Fn() + 'static,
    redo_callback: impl Fn() + 'static,
) -> bool {
    record_external_action_entry_id(undo, log, name, undo_callback, redo_callback).is_ok()
}

/// Registers an already-applied external edit and returns the exact standalone
/// history identity from the same critical section. `Ok(None)` means an open
/// transaction collected the action and will assign its identity when committed.
pub(crate) fn record_external_action_entry_id(
    undo: *mut std::ffi::c_void,
    log: *const std::ffi::c_void,
    name: &str,
    undo_callback: impl Fn() + 'static,
    redo_callback: impl Fn() + 'static,
) -> Result<Option<u64>, ()> {
    record_external_action_with_entry_id(
        undo,
        log,
        name,
        undo_callback,
        redo_callback,
        false,
    )
}

/// The same entry as `record_external_action`, for edits whose native call
/// passed `recordAppliedAction(..., true)` and folded a repeated edit inside
/// the coalescing window into one history entry.
pub(crate) fn record_external_action_coalesced(
    undo: *mut std::ffi::c_void,
    log: *const std::ffi::c_void,
    name: &str,
    undo_callback: impl Fn() + 'static,
    redo_callback: impl Fn() + 'static,
) -> bool {
    record_external_action_with(undo, log, name, undo_callback, redo_callback, true)
}

fn record_external_action_with(
    undo: *mut std::ffi::c_void,
    log: *const std::ffi::c_void,
    name: &str,
    undo_callback: impl Fn() + 'static,
    redo_callback: impl Fn() + 'static,
    coalesce: bool,
) -> bool {
    record_external_action_with_entry_id(
        undo,
        log,
        name,
        undo_callback,
        redo_callback,
        coalesce,
    )
    .is_ok()
}

fn record_external_action_with_entry_id(
    undo: *mut std::ffi::c_void,
    log: *const std::ffi::c_void,
    name: &str,
    undo_callback: impl Fn() + 'static,
    redo_callback: impl Fn() + 'static,
    coalesce: bool,
) -> Result<Option<u64>, ()> {
    record_applied_action_with_entry_id(
        EditHandles {
            tempo: std::ptr::null_mut(),
            undo,
            log,
            sample_rate: 0.0,
        },
        name.to_owned(),
        undo_callback,
        redo_callback,
        coalesce,
    )
}

/// The whole of the C++ `set_tempo`: clamp the control, write an event at the
/// playhead, move the displayed BPM with it, and put both halves in one
/// history entry. Carried over verbatim from the comment that guarded it:
///
/// The ordinary tempo control writes an event at the current playhead. Keep
/// that event and the transport's displayed BPM in one history entry;
/// otherwise Undo changes the number shown by the UI but leaves the tempo map
/// used by beat/sample conversion behind.
fn set_tempo_at(h: EditHandles, playhead: u64, bpm: f32) -> bool {
    if !bpm.is_finite() {
        return false;
    }
    let bounded = bpm.clamp(20.0, 300.0);
    // Writing the event anchors the map at this rate, so only the shared
    // supported range may commit, like the signature dispatcher: a merely
    // positive rate is refused by the kernel below yet would still move
    // the displayed BPM and record a history entry here.
    if !crate::dsp_limits::is_supported_sample_rate(h.sample_rate) {
        return false;
    }
    let sample = playhead;
    let before_event = event_at(h.tempo, sample);
    let before_tempo = unsafe { hirari_tempo_map_get_current_bpm(h.tempo) };

    unsafe {
        hirari_tempo_map_add_tempo(h.tempo, sample, f64::from(bounded), h.sample_rate, false);
        hirari_tempo_map_set_current_bpm(h.tempo, bounded);
    }

    // The first application above stays at the captured (live) rate; the
    // recorded pair replays through the conversion helpers, so undo/redo
    // after a sample-rate switch land at the rescaled coordinates.
    record_applied_action(
        h,
        "Set Tempo".to_owned(),
        move || apply_set_tempo_undo(h, sample, before_event, before_tempo),
        move || apply_set_tempo_redo(h, sample, bounded),
        false,
    );
    true
}

#[path = "hirari_core_engine_tempo_impl.rs"]
mod impl_;
pub(crate) use impl_::*;

#[cfg(test)]
mod set_tempo_at_replay_tests {
    //! `set_tempo_at` recorded at 44.1 kHz, replayed after the map was
    //! rescaled to 48 kHz: undo/redo must land at the converted position
    //! (192000, beat 4) and leave the recorded rate at 48 kHz, so a later
    //! rescale back to 44.1 kHz round-trips instead of no-oping on a
    //! re-poisoned rate. Beat 4 at 60 BPM is 4 seconds of audio.
    use super::{convert_replay_sample, event_at, samples_to_beats, set_tempo_at, EditHandles};
    use crate::tempo::{
        hirari_tempo_map_add_tempo, hirari_tempo_map_clear, hirari_tempo_map_create,
        hirari_tempo_map_destroy, hirari_tempo_map_get_current_bpm,
        hirari_tempo_map_rescale_for_sample_rate, hirari_tempo_map_set_current_bpm,
        recorded_sample_rate,
    };
    use crate::undo_transaction::{
        hirari_undo_manager_apply_and_invoke, hirari_undo_manager_create,
        hirari_undo_manager_destroy,
    };

    const RATE_44K: f64 = 44_100.0;
    const RATE_48K: f64 = 48_000.0;
    const BEAT4_44K: u64 = 176_400;
    const BEAT4_48K: u64 = 192_000;

    struct Fixture {
        tempo: *mut std::ffi::c_void,
        undo: *mut std::ffi::c_void,
    }

    impl Fixture {
        fn new() -> Self {
            let tempo = hirari_tempo_map_create();
            let undo = hirari_undo_manager_create(8, 0);
            assert!(!tempo.is_null() && !undo.is_null());
            Self { tempo, undo }
        }

        fn handles(&self, sample_rate: f64) -> EditHandles {
            EditHandles {
                tempo: self.tempo,
                undo: self.undo,
                log: std::ptr::null(),
                sample_rate,
            }
        }

        /// The default 60 BPM map at 44.1 kHz, displayed BPM 60.
        fn seed_default(&self) {
            unsafe {
                assert!(hirari_tempo_map_clear(self.tempo, RATE_44K, 60.0));
                hirari_tempo_map_set_current_bpm(self.tempo, 60.0);
            }
        }

        fn seed_event_at_beat4(&self, bpm: f64, ramp: bool) {
            unsafe {
                assert!(hirari_tempo_map_add_tempo(
                    self.tempo,
                    BEAT4_44K,
                    bpm,
                    RATE_44K,
                    ramp
                ));
                hirari_tempo_map_set_current_bpm(self.tempo, bpm as f32);
            }
        }

        fn rescale(&self, new_rate: f64) {
            assert!(unsafe { hirari_tempo_map_rescale_for_sample_rate(self.tempo, new_rate) });
        }

        fn apply(&self, redo: bool) -> bool {
            unsafe { hirari_undo_manager_apply_and_invoke(self.undo, redo) }
        }

        fn summary(&self) -> Vec<(u64, f64, bool)> {
            super::read_events(self.tempo)
                .iter()
                .map(|event| (event.sample_pos, event.bpm, event.ramp))
                .collect()
        }

        fn current_bpm(&self) -> f32 {
            unsafe { hirari_tempo_map_get_current_bpm(self.tempo) }
        }

        fn recorded_rate(&self) -> Option<f64> {
            recorded_sample_rate(self.tempo)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            unsafe {
                hirari_undo_manager_destroy(self.undo);
                hirari_tempo_map_destroy(self.tempo);
            }
        }
    }

    #[test]
    fn set_tempo_undo_redo_replay_at_converted_position_after_rescale() {
        let fx = Fixture::new();
        fx.seed_default();
        fx.seed_event_at_beat4(90.0, true);
        assert!(set_tempo_at(fx.handles(RATE_44K), BEAT4_44K, 123.0));
        // Live first application at the captured coordinates.
        assert_eq!(fx.summary(), vec![(0, 60.0, false), (BEAT4_44K, 123.0, false)]);
        assert_eq!(fx.current_bpm(), 123.0);

        fx.rescale(RATE_48K);
        assert_eq!(fx.summary(), vec![(0, 60.0, false), (BEAT4_48K, 123.0, false)]);
        assert_eq!(fx.recorded_rate(), Some(RATE_48K));

        // Undo restores the pre-edit event at the CONVERTED position, with
        // its ramp, and must not re-poison the recorded rate via add_tempo.
        assert!(fx.apply(false), "undo must apply");
        assert_eq!(fx.summary(), vec![(0, 60.0, false), (BEAT4_48K, 90.0, true)]);
        assert_eq!(fx.current_bpm(), 90.0);
        assert_eq!(fx.recorded_rate(), Some(RATE_48K));
        assert_eq!(samples_to_beats(fx.handles(RATE_48K), BEAT4_48K), 4.0);

        assert!(fx.apply(true), "redo must apply");
        assert_eq!(fx.summary(), vec![(0, 60.0, false), (BEAT4_48K, 123.0, false)]);
        assert_eq!(fx.current_bpm(), 123.0);
        assert_eq!(fx.recorded_rate(), Some(RATE_48K));
        assert_eq!(samples_to_beats(fx.handles(RATE_48K), BEAT4_48K), 4.0);

        // No poisoning: rescaling back to 44.1 kHz actually rescales (a
        // stale-rate replay would have left the recorded rate at 44.1 kHz,
        // making this call a no-op at the wrong position).
        fx.rescale(RATE_44K);
        assert_eq!(fx.summary(), vec![(0, 60.0, false), (BEAT4_44K, 123.0, false)]);
        assert_eq!(fx.recorded_rate(), Some(RATE_44K));
    }

    #[test]
    fn set_tempo_undo_none_remove_path_replays_at_converted_position() {
        let fx = Fixture::new();
        fx.seed_default();
        // No event at the playhead: the undo arm is removal.
        assert!(set_tempo_at(fx.handles(RATE_44K), BEAT4_44K, 123.0));
        assert_eq!(fx.summary(), vec![(0, 60.0, false), (BEAT4_44K, 123.0, false)]);

        fx.rescale(RATE_48K);
        assert_eq!(fx.summary(), vec![(0, 60.0, false), (BEAT4_48K, 123.0, false)]);

        // The removal must target the converted 192000, not stale 176400
        // (which no longer exists), and must keep the recorded rate.
        assert!(fx.apply(false), "undo must apply");
        assert_eq!(fx.summary(), vec![(0, 60.0, false)]);
        assert!(event_at(fx.tempo, BEAT4_48K).is_none());
        assert_eq!(fx.current_bpm(), 60.0);
        assert_eq!(fx.recorded_rate(), Some(RATE_48K));

        assert!(fx.apply(true), "redo must apply");
        assert_eq!(fx.summary(), vec![(0, 60.0, false), (BEAT4_48K, 123.0, false)]);
        assert_eq!(fx.current_bpm(), 123.0);
        assert_eq!(fx.recorded_rate(), Some(RATE_48K));
        assert_eq!(samples_to_beats(fx.handles(RATE_48K), BEAT4_48K), 4.0);

        fx.rescale(RATE_44K);
        assert_eq!(fx.summary(), vec![(0, 60.0, false), (BEAT4_44K, 123.0, false)]);
    }

    #[test]
    fn set_tempo_replay_without_rate_switch_is_identity() {
        // The conversion guard is the identity when the rates agree (and
        // for invalid rates), so a same-rate replay re-applies at the
        // captured coordinates verbatim.
        assert_eq!(convert_replay_sample(BEAT4_44K, RATE_44K, RATE_44K), BEAT4_44K);
        assert_eq!(convert_replay_sample(BEAT4_44K, RATE_44K, 0.0), BEAT4_44K);
        assert_eq!(convert_replay_sample(BEAT4_44K, f64::NAN, RATE_48K), BEAT4_44K);
        assert_eq!(convert_replay_sample(BEAT4_44K, RATE_44K, RATE_48K), BEAT4_48K);

        let fx = Fixture::new();
        fx.seed_default();
        fx.seed_event_at_beat4(90.0, false);
        assert!(set_tempo_at(fx.handles(RATE_44K), BEAT4_44K, 123.0));
        assert!(fx.apply(false), "undo must apply");
        assert_eq!(fx.summary(), vec![(0, 60.0, false), (BEAT4_44K, 90.0, false)]);
        assert_eq!(fx.current_bpm(), 90.0);
        assert_eq!(fx.recorded_rate(), Some(RATE_44K));
        assert!(fx.apply(true), "redo must apply");
        assert_eq!(fx.summary(), vec![(0, 60.0, false), (BEAT4_44K, 123.0, false)]);
        assert_eq!(fx.recorded_rate(), Some(RATE_44K));
    }

    #[test]
    fn set_tempo_at_refuses_rates_outside_the_shared_range() {
        // The event write anchors the map at the handles' rate, so a merely
        // positive device rate must refuse before the event, the displayed
        // BPM, or the history entry moves.
        let fx = Fixture::new();
        fx.seed_default();
        for rejected in [0.0, -1.0, 100.0, 7_999.9, 384_000.1, 1.0e9, f64::NAN, f64::INFINITY] {
            assert!(
                !set_tempo_at(fx.handles(rejected), BEAT4_44K, 123.0),
                "rate {rejected} must refuse the tempo write"
            );
            assert_eq!(fx.summary(), vec![(0, 60.0, false)], "rate {rejected}");
            assert_eq!(fx.current_bpm(), 60.0, "rate {rejected}");
            assert_eq!(fx.recorded_rate(), Some(RATE_44K), "rate {rejected}");
        }
        assert!(!fx.apply(false), "a refused write records no history entry");
        for accepted in [
            crate::dsp_limits::MIN_SAMPLE_RATE,
            crate::dsp_limits::MAX_SAMPLE_RATE,
        ] {
            let fx = Fixture::new();
            fx.seed_default();
            assert!(
                set_tempo_at(fx.handles(accepted), BEAT4_44K, 123.0),
                "rate {accepted} must stay admitted"
            );
            assert_eq!(fx.summary(), vec![(0, 60.0, false), (BEAT4_44K, 123.0, false)]);
            assert_eq!(fx.current_bpm(), 123.0);
            assert_eq!(fx.recorded_rate(), Some(accepted));
        }
    }
}
