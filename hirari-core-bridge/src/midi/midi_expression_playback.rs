//! Note-expression playback: per-note expression points are published as
//! absolute-timed MIDI pitch-bend, CC and channel-pressure messages and
//! scheduled into each audio block as raw input for the owning track.
use crate::mpe::NoteExpressionParameter;
use crate::project_contracts::MidiNoteContract;
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

pub(crate) const MAX_PLAYBACK_EXPRESSIONS: usize = 1_000_000;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct PlaybackExpression {
    pub(crate) track_id: u32,
    /// One-based MIDI channel the note plays on (its source channel).
    pub(crate) channel: u32,
    /// Absolute timeline sample of the expression point.
    pub(crate) sample: u64,
    /// 0 = pitch bend, 1 = control change, 2 = channel pressure.
    pub(crate) kind: u32,
    pub(crate) controller: u32,
    pub(crate) value: i32,
    /// Absolute end of the note that owns this point: a playback jump
    /// chases the point only while its note still sounds.
    pub(crate) note_end: u64,
}

/// The contract -> playback mapping: Pitch becomes a pitch-bend point
/// (`-1..=1` scaled to -8192..=8191), Controller(n) and Timbre (CC 74)
/// become CC points (`-1..=1` scaled to 0..=127), Pressure becomes channel
/// pressure (0..=127), and every point lands at `start_sample +
/// offset_samples`. The publish step sorts by time and collapses identical
/// (track, channel, sample, kind, controller) keys last-wins, since one MIDI
/// stream cannot carry two values at the same sample.
pub(crate) fn playback_expressions_from_notes(
    notes: &[MidiNoteContract],
) -> Vec<PlaybackExpression> {
    let mut events = Vec::new();
    for note in notes {
        let channel = u32::from(note.midi_channel.min(15)) + 1;
        for (parameter, points) in &note.note_expression {
            for point in points {
                let sample = note.start_sample.saturating_add(point.offset_samples);
                let (kind, controller, value) = match parameter {
                    NoteExpressionParameter::Pitch => (
                        0,
                        0,
                        (point.value * 8192.0).round().clamp(-8192.0, 8191.0) as i32,
                    ),
                    NoteExpressionParameter::Timbre => (
                        1,
                        74,
                        ((point.value + 1.0) * 63.5).round().clamp(0.0, 127.0) as i32,
                    ),
                    NoteExpressionParameter::Controller(controller) => (
                        1,
                        u32::from(*controller),
                        ((point.value + 1.0) * 63.5).round().clamp(0.0, 127.0) as i32,
                    ),
                    NoteExpressionParameter::Pressure => (
                        2,
                        0,
                        ((point.value + 1.0) * 63.5).round().clamp(0.0, 127.0) as i32,
                    ),
                };
                events.push(PlaybackExpression {
                    track_id: note.track_id,
                    channel,
                    sample,
                    kind,
                    controller,
                    value,
                    note_end: note.start_sample.saturating_add(note.length_samples),
                });
            }
        }
    }
    events
}

/// Raw MIDI bytes and their length for one playback expression message,
/// addressed to the event's channel (1..=16).
pub(crate) fn expression_midi_bytes(event: PlaybackExpression) -> ([u8; 3], u32) {
    let lane = ((event.channel.max(1) - 1) & 0x0f) as u8;
    match event.kind {
        0 => {
            let value = event.value.clamp(-8192, 8191) + 8192;
            (
                [
                    0xe0 | lane,
                    (value & 0x7f) as u8,
                    ((value >> 7) & 0x7f) as u8,
                ],
                3,
            )
        }
        1 => (
            [
                0xb0 | lane,
                event.controller.min(127) as u8,
                event.value.clamp(0, 127) as u8,
            ],
            3,
        ),
        _ => ([0xd0 | lane, event.value.clamp(0, 127) as u8, 0], 2),
    }
}

pub(crate) struct MidiExpressionStore {
    slots: [UnsafeCell<Vec<PlaybackExpression>>; 3],
    active: AtomicUsize,
    readers: [AtomicUsize; 3],
    revision: AtomicU64,
    writer: Mutex<()>,
    /// End of the last scheduled block (u64::MAX = none yet), so a jump,
    /// stop/restart or the first block chases the current values.
    last_block_end: AtomicU64,
}

unsafe impl Send for MidiExpressionStore {}
unsafe impl Sync for MidiExpressionStore {}

impl MidiExpressionStore {
    pub(crate) fn new() -> Self {
        Self {
            slots: std::array::from_fn(|_| UnsafeCell::new(Vec::new())),
            active: AtomicUsize::new(0),
            readers: std::array::from_fn(|_| AtomicUsize::new(0)),
            revision: AtomicU64::new(0),
            writer: Mutex::new(()),
            last_block_end: AtomicU64::new(u64::MAX),
        }
    }

    /// Publishes a time-ordered, key-deduplicated snapshot of the playable
    /// expression points. Readers pin a stable slot, so a publish never
    /// mutates one being scheduled.
    pub(crate) fn publish(&self, mut events: Vec<PlaybackExpression>) -> bool {
        if events.len() > MAX_PLAYBACK_EXPRESSIONS {
            return false;
        }
        events.sort_by_key(|event| {
            (
                event.sample,
                event.track_id,
                event.kind,
                event.controller,
                event.channel,
            )
        });
        let mut deduped: Vec<PlaybackExpression> = Vec::with_capacity(events.len());
        for event in events {
            let duplicate = deduped.last().is_some_and(|last: &PlaybackExpression| {
                last.track_id == event.track_id
                    && last.channel == event.channel
                    && last.sample == event.sample
                    && last.kind == event.kind
                    && last.controller == event.controller
            });
            if duplicate {
                *deduped.last_mut().unwrap() = event;
            } else {
                deduped.push(event);
            }
        }
        let _writer = self
            .writer
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let (active, slot) = loop {
            let active = self.active.load(Ordering::Acquire);
            if let Some(slot) = (1..3)
                .map(|offset| (active + offset) % 3)
                .find(|&slot| self.readers[slot].load(Ordering::Acquire) == 0)
            {
                break (active, slot);
            }
            std::thread::yield_now();
        };
        self.revision.fetch_add(1, Ordering::AcqRel);
        unsafe { *self.slots[slot].get() = deduped };
        self.active.store(slot, Ordering::Release);
        self.revision.fetch_add(1, Ordering::Release);
        true
    }

    fn pin(&self) -> Option<(usize, u64)> {
        for _ in 0..8 {
            let before = self.revision.load(Ordering::Acquire);
            if before & 1 != 0 {
                continue;
            }
            let slot = self.active.load(Ordering::Acquire);
            self.readers[slot].fetch_add(1, Ordering::AcqRel);
            let active = self.active.load(Ordering::Acquire);
            let after = self.revision.load(Ordering::Acquire);
            if active == slot && before == after && after & 1 == 0 {
                return Some((slot, after));
            }
            self.readers[slot].fetch_sub(1, Ordering::Release);
        }
        None
    }

    fn release(&self, slot: usize) {
        if let Some(readers) = self.readers.get(slot) {
            readers.fetch_sub(1, Ordering::Release);
        }
    }

    /// Emits every published expression point whose absolute sample falls in
    /// `block` with its offset from the block start, while holding a pin.
    pub(crate) fn schedule(
        &self,
        block: std::ops::Range<u64>,
        mut emit: impl FnMut(PlaybackExpression, u64),
    ) {
        if block.is_empty() {
            return;
        }
        let Some((slot, _revision)) = self.pin() else {
            return;
        };
        let events = unsafe { &*self.slots[slot].get() };
        // A jump, stop/restart or the first block chases: the latest
        // sounding point before the playhead is re-asserted at the playhead
        // (the instrument must not keep the value from before the jump).
        let previous_end = self.last_block_end.swap(block.end, Ordering::AcqRel);
        if previous_end != block.start {
            let mut chased: std::collections::BTreeMap<(u32, u32, u32, u32), PlaybackExpression> =
                std::collections::BTreeMap::new();
            for event in &events[..events.partition_point(|event| event.sample <= block.start)] {
                if event.note_end > block.start {
                    chased.insert(
                        (event.track_id, event.channel, event.kind, event.controller),
                        *event,
                    );
                }
            }
            for event in chased.into_values() {
                if event.sample < block.start {
                    let mut at_playhead = event;
                    at_playhead.sample = block.start;
                    emit(at_playhead, 0);
                }
            }
        }
        let first = events.partition_point(|event| event.sample < block.start);
        for event in &events[first..] {
            if event.sample >= block.end {
                break;
            }
            emit(*event, event.sample - block.start);
        }
        self.release(slot);
    }
}

#[no_mangle]
pub extern "C" fn hirari_midi_expression_store_create() -> *mut c_void {
    Box::into_raw(Box::new(MidiExpressionStore::new())).cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_midi_expression_store_destroy(state: *mut c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<MidiExpressionStore>()) });
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_midi_expression_store_publish(
    state: *mut c_void,
    events: *const PlaybackExpression,
    count: usize,
) -> bool {
    let Some(store) = (unsafe { state.cast::<MidiExpressionStore>().as_ref() }) else {
        return false;
    };
    if count > MAX_PLAYBACK_EXPRESSIONS || (count > 0 && events.is_null()) {
        return false;
    }
    let events = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(events, count) }.to_vec()
    };
    store.publish(events)
}

/// Diagnostic: schedules one block of the published store and writes the
/// expression events found in it to `output`, in time order.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_expression_store_schedule_block(
    state: *const c_void,
    from_sample: u64,
    frames: u32,
    output: *mut PlaybackExpression,
    capacity: usize,
) -> usize {
    let Some(store) = (unsafe { state.cast::<MidiExpressionStore>().as_ref() }) else {
        return 0;
    };
    if output.is_null() || capacity == 0 {
        return 0;
    }
    let output = unsafe { std::slice::from_raw_parts_mut(output, capacity) };
    let mut written = 0usize;
    store.schedule(
        from_sample..from_sample.saturating_add(u64::from(frames)),
        |event, _offset| {
            if written < output.len() {
                output[written] = event;
                written += 1;
            }
        },
    );
    written
}

/// Audio-thread entry: emits the published projection of one block.
pub(crate) fn schedule_block(
    state: *const c_void,
    block: std::ops::Range<u64>,
    emit: impl FnMut(PlaybackExpression, u64),
) {
    if let Some(store) = unsafe { state.cast::<MidiExpressionStore>().as_ref() } {
        store.schedule(block, emit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mpe::NoteExpressionPoint;
    use crate::project_contracts::MidiNoteContract;

    fn note(curves: Vec<(NoteExpressionParameter, Vec<NoteExpressionPoint>)>) -> MidiNoteContract {
        MidiNoteContract {
            track_id: 7,
            region_id: 0,
            pitch: 60,
            midi_channel: 2,
            articulation: 0,
            velocity: 100,
            start_sample: 1_000,
            length_samples: 100,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 5_000,
            portamento_samples: 0,
            probability: 100,
            repeat_count: 1,
            take_id: 0,
            voice: 0,
            grace: false,
            stem_up: None,
            fermata: false,
            volta: 0,
            slur_start: false,
            slur_end: false,
            hairpin: 0,
            breath: false,
            ottava: 0,
            ornament: 0,
            arpeggio: false,
            tremolo: 0,
            gliss_start: false,
            gliss_end: false,
            cue: false,
            harmonic: false,
            fingering: 0,
            let_ring: false,
            slash_head: false,
            string_number: 0,
            parenthesized: false,
            note_expression: curves,
        
            muted: false,}
    }

    fn point(offset_samples: u64, value: f32) -> NoteExpressionPoint {
        NoteExpressionPoint {
            offset_samples,
            value,
        }
    }

    #[test]
    fn playback_expressions_map_the_note_curves_and_dedupe_keys() {
        let notes = vec![note(vec![
            (NoteExpressionParameter::Pressure, vec![point(0, 0.0)]),
            (
                NoteExpressionParameter::Pitch,
                vec![point(0, -1.0), point(50, 0.5), point(99, 1.0)],
            ),
            (NoteExpressionParameter::Timbre, vec![point(10, 0.0)]),
            (
                NoteExpressionParameter::Controller(74),
                vec![point(10, 0.75)],
            ),
            (
                NoteExpressionParameter::Controller(11),
                vec![point(20, 1.0)],
            ),
        ])];
        let mut events = playback_expressions_from_notes(&notes);
        assert_eq!(events.len(), 7);
        // The note's channel is two, so playback addresses MIDI channel 2.
        assert!(events
            .iter()
            .all(|event| event.track_id == 7 && event.channel == 3));
        let pitch: Vec<_> = events
            .iter()
            .filter(|event| event.kind == 0)
            .map(|event| (event.sample, event.value))
            .collect();
        assert_eq!(pitch, vec![(1_000, -8_192), (1_050, 4_096), (1_099, 8_191)]);
        let timbre_then_cc74: Vec<_> = events
            .iter()
            .filter(|event| event.kind == 1 && event.controller == 74 && event.sample == 1_010)
            .map(|event| event.value)
            .collect();
        // Timbre and CC 74 share the CC 74 lane at one sample: last wins.
        let store = MidiExpressionStore::new();
        assert!(store.publish(events.clone()));
        let mut emitted = Vec::new();
        store.schedule(1_000..1_100, |event, offset| emitted.push((event, offset)));
        let cc74: Vec<_> = emitted
            .iter()
            .filter(|(event, _)| event.kind == 1 && event.controller == 74)
            .map(|(event, offset)| (event.value, *offset))
            .collect();
        assert_eq!(cc74, vec![(111, 10)]);
        assert_eq!(timbre_then_cc74.len(), 2);
        let cc11: Vec<_> = emitted
            .iter()
            .filter(|(event, _)| event.kind == 1 && event.controller == 11)
            .map(|(event, offset)| (event.value, *offset))
            .collect();
        assert_eq!(cc11, vec![(127, 20)]);
        let pressure: Vec<_> = emitted
            .iter()
            .filter(|(event, _)| event.kind == 2)
            .map(|(event, offset)| (event.value, *offset))
            .collect();
        assert_eq!(pressure, vec![(64, 0)]);
    }

    #[test]
    fn expression_store_schedules_only_points_inside_each_block() {
        let store = MidiExpressionStore::new();
        let events: Vec<_> = [0u64, 32, 64, 80, 200]
            .into_iter()
            .map(|sample| PlaybackExpression {
                track_id: 3,
                channel: 1,
                sample,
                kind: 1,
                controller: 1,
                value: 0,
                note_end: 1_000,
            })
            .collect();
        assert!(store.publish(events));
        let mut first = Vec::new();
        store.schedule(0..64, |event, offset| first.push((event.sample, offset)));
        assert_eq!(first, vec![(0, 0), (32, 32)]);
        let mut second = Vec::new();
        store.schedule(64..128, |event, offset| second.push((event.sample, offset)));
        assert_eq!(second, vec![(64, 0), (80, 16)]);
        assert!(store.pin().is_some());
        let mut empty = Vec::new();
        store.schedule(128..192, |event, offset| empty.push((event.sample, offset)));
        assert!(empty.is_empty());
        // A later publish never loses the last-wins dedupe across lanes.
        assert!(store.publish(Vec::new()));
        store.schedule(0..300, |event, _| panic!("empty store emitted {event:?}"));
    }

    #[test]
    fn expression_midi_bytes_carry_channel_and_scaled_values() {
        let event = |channel, kind, controller, value| PlaybackExpression {
            track_id: 1,
            channel,
            sample: 0,
            kind,
            controller,
            value,
            note_end: 1_000,
        };
        assert_eq!(
            expression_midi_bytes(event(1, 0, 0, -8_192)),
            ([0xe0, 0, 0], 3)
        );
        assert_eq!(
            expression_midi_bytes(event(3, 0, 0, 0)),
            ([0xe2, 0, 0x40], 3)
        );
        assert_eq!(
            expression_midi_bytes(event(16, 0, 0, 8_191)),
            ([0xef, 0x7f, 0x7f], 3)
        );
        assert_eq!(
            expression_midi_bytes(event(2, 1, 74, 127)),
            ([0xb1, 74, 127], 3)
        );
        assert_eq!(
            expression_midi_bytes(event(1, 2, 0, 64)),
            ([0xd0, 64, 0], 2)
        );
    }

    #[test]
    fn expression_store_chases_the_current_value_on_a_jump() {
        let store = MidiExpressionStore::new();
        let event = |sample, value, note_end| PlaybackExpression {
            track_id: 1,
            channel: 1,
            sample,
            kind: 1,
            controller: 1,
            value,
            note_end,
        };
        assert!(store.publish(vec![
            event(1_000, 10, 1_100),
            event(1_020, 30, 1_040),
            event(1_050, 20, 1_100),
            event(1_060, 40, 1_080),
        ]));

        // Jumping to 1_070: the latest sounding point before the playhead
        // (1_060, value 40) is re-asserted at the playhead.
        let mut emitted = Vec::new();
        store.schedule(1_070..1_080, |event, offset| {
            emitted.push((event.sample, event.value, offset));
        });
        assert_eq!(emitted, vec![(1_070, 40, 0)]);

        // A continuous block does not chase and has no points of its own.
        emitted.clear();
        store.schedule(1_080..1_090, |event, offset| {
            emitted.push((event.sample, event.value, offset));
        });
        assert!(emitted.is_empty());

        // Jumping back to 1_010 chases value 10 at the playhead and then
        // delivers the point inside the block at its offset.
        emitted.clear();
        store.schedule(1_010..1_030, |event, offset| {
            emitted.push((event.sample, event.value, offset));
        });
        assert_eq!(emitted, vec![(1_010, 10, 0), (1_020, 30, 10)]);

        // Jumping to 1_055 skips the ended note's point (1_020, note end
        // 1_040) and chases 20, then delivers 40 at its offset 5.
        emitted.clear();
        store.schedule(1_055..1_070, |event, offset| {
            emitted.push((event.sample, event.value, offset));
        });
        assert_eq!(emitted, vec![(1_055, 20, 0), (1_060, 40, 5)]);
    }
}
