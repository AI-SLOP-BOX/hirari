#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ScheduledMidiNoteFfi {
    pub track_id: u32,
    pub pitch: u8,
    pub velocity: u8,
    pub midi_channel: u8,
    pub articulation_id: u8,
    pub start_sample: u64,
    pub length_samples: u64,
    pub probability: u8,
    pub region_id: u32,
    /// Volta ending role (batch 585): 0 none, 1 first ending,
    /// 2 second ending; the block stage filter mutes per pass.
    pub volta: u8,
}

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread;

/// Serializes native MIDI publication/history registration with undo callback
/// replay and project/history resets. Acquisition order is always this gate
/// before `MidiSnapshotStore::edit`, then the undo manager.
pub(crate) static MIDI_EDIT_GATE: Mutex<()> = Mutex::new(());

/// Proof that the caller currently owns [`MIDI_EDIT_GATE`]. Project-reset
/// helpers take this guard instead of locking recursively, which lets native
/// and authoring state be replaced in one uninterrupted critical section.
pub(crate) struct MidiEditGateGuard {
    _guard: MutexGuard<'static, ()>,
}

impl MidiEditGateGuard {
    pub(crate) fn lock() -> Self {
        Self {
            _guard: MIDI_EDIT_GATE
                .lock()
                .unwrap_or_else(|error| error.into_inner()),
        }
    }
}

#[path = "midi_note_edit_store.rs"]
mod store_;
pub(crate) use store_::*;

/// Publishes and records one replacement while the caller holds `store.edit`.
/// Keeping history registration inside the edit critical section makes callback
/// order match snapshot publication order for concurrent control-plane edits.
fn replace_notes_locked(
    store: &MidiSnapshotStore,
    mut notes: Vec<ScheduledMidiNoteFfi>,
    record_undo: bool,
    force_undo: bool,
    undo: *mut c_void,
    log: *const c_void,
    entry_id: &mut u64,
) -> bool {
    *entry_id = 0;
    if notes.len() > 100_000 {
        return false;
    }
    // Match the canonical playback ordering before deciding whether an undo
    // entry is needed; callers may provide the same notes in a different order.
    notes.sort_by_key(|note| note.start_sample);
    let before = store.snapshot_notes();
    if record_undo && !force_undo && before == notes {
        return true;
    }
    let Some(changed) = publish_snapshot(store, &notes, true) else {
        return false;
    };
    if record_undo {
        let callback_store = store as *const MidiSnapshotStore;
        let undo_before = before.clone();
        let after = notes;
        match crate::record_external_action_entry_id(
            undo,
            log,
            "Replace MIDI Notes",
            move || replay_snapshot(callback_store, &undo_before),
            move || replay_snapshot(callback_store, &after),
        ) {
            Ok(id) => *entry_id = id.unwrap_or(0),
            Err(()) => {
                // Publishing an edit without a reachable undo callback would make
                // the operation permanently non-undoable while reporting success.
                // Restore the prior immutable snapshot before surfacing failure.
                let _ = publish_snapshot(store, &before, false);
                return false;
            }
        }
    }
    store.invalidate_freezes(&changed);
    true
}

fn replace_notes(
    store: &MidiSnapshotStore,
    notes: Vec<ScheduledMidiNoteFfi>,
    record_undo: bool,
    undo: *mut c_void,
    log: *const c_void,
    entry_id: &mut u64,
) -> bool {
    let _edit = store.edit.lock().unwrap_or_else(|error| error.into_inner());
    replace_notes_locked(store, notes, record_undo, false, undo, log, entry_id)
}

#[no_mangle]
pub extern "C" fn hirari_midi_snapshot_store_create() -> *mut c_void {
    Box::into_raw(Box::new(MidiSnapshotStore::new())).cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_midi_snapshot_store_destroy(store: *mut c_void) {
    if !store.is_null() {
        drop(unsafe { Box::from_raw(store.cast::<MidiSnapshotStore>()) });
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_midi_snapshot_store_publish(
    store: *mut c_void,
    notes: *const ScheduledMidiNoteFfi,
    count: usize,
) -> bool {
    let _gate = MIDI_EDIT_GATE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let Some(store) = (unsafe { store.cast::<MidiSnapshotStore>().as_ref() }) else {
        return false;
    };
    if count > 100_000 || (count > 0 && notes.is_null()) {
        return false;
    }
    let notes = if count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(notes, count) }
    };
    let Some(changed) = publish_snapshot(store, notes, true) else {
        return false;
    };
    store.invalidate_freezes(&changed);
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_midi_snapshot_store_pin(
    store: *const c_void,
    output: *mut MidiSnapshotView,
) -> bool {
    let Some(store) = (unsafe { store.cast::<MidiSnapshotStore>().as_ref() }) else {
        return false;
    };
    let Some(view) = store.pin() else {
        return false;
    };
    if output.is_null() {
        store.release(view.slot);
        return false;
    }
    unsafe { output.write(view) };
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_midi_snapshot_store_release(store: *const c_void, slot: usize) {
    if let Some(store) = unsafe { store.cast::<MidiSnapshotStore>().as_ref() } {
        store.release(slot);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_midi_snapshot_store_revision(store: *const c_void) -> u64 {
    unsafe { store.cast::<MidiSnapshotStore>().as_ref() }
        .map_or(0, |store| store.revision.load(Ordering::Acquire))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_midi_scheduled_note_end(note: *const ScheduledMidiNoteFfi) -> u64 {
    let Some(note) = (unsafe { note.as_ref() }) else {
        return 0;
    };
    note.start_sample.saturating_add(note.length_samples)
}

const UNCHANGED: i64 = -1;
const INVALID: i64 = -2;

/// Observable outcome of a checked native note upsert. `Unchanged` still lets
/// the authoring layer apply a metadata-only edit and record its own history.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MidiNoteUpsertResult {
    Rejected = 0,
    Accepted = 1,
    Unchanged = 2,
}

fn valid_upsert_fields(pitch: u8, velocity: u8, start_sample: u64, length_samples: u64) -> bool {
    pitch <= 127
        && (1..=127).contains(&velocity)
        && length_samples != 0
        && start_sample.checked_add(length_samples).is_some()
}

fn upsert_note(
    notes: &mut Vec<ScheduledMidiNoteFfi>,
    track_id: u32,
    pitch: u8,
    velocity: u8,
    start_sample: u64,
    length_samples: u64,
) -> MidiNoteUpsertResult {
    if notes.len() > 100_000 || !valid_upsert_fields(pitch, velocity, start_sample, length_samples)
    {
        return MidiNoteUpsertResult::Rejected;
    }
    if let Some(note) = notes.iter_mut().find(|note| {
        note.track_id == track_id
            && note.pitch == pitch
            && note.midi_channel == 0
            && note.start_sample == start_sample
            && note.region_id == 0
    }) {
        if note.velocity == velocity && note.length_samples == length_samples {
            return MidiNoteUpsertResult::Unchanged;
        }
        note.velocity = velocity;
        note.length_samples = length_samples;
        return MidiNoteUpsertResult::Accepted;
    }
    if notes.len() == 100_000 {
        return MidiNoteUpsertResult::Rejected;
    }
    notes.push(ScheduledMidiNoteFfi {
        track_id,
        pitch,
        velocity,
        midi_channel: 0,
        articulation_id: 0,
        start_sample,
        length_samples,
        probability: 100,
        region_id: 0,
        volta: 0,
    });
    MidiNoteUpsertResult::Accepted
}

/// Validates and builds both playback orderings for the immutable scheduled
/// note snapshot. Rust owns the stable ordering policy; native code keeps the
/// snapshot buffers because its real-time callback dispatches to Track objects.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_snapshot_build(
    notes: *mut ScheduledMidiNoteFfi,
    count: usize,
    indices_by_end: *mut usize,
    index_capacity: usize,
) -> bool {
    if count > 100_000
        || (count > 0 && (notes.is_null() || indices_by_end.is_null()))
        || index_capacity < count
    {
        return false;
    }
    if count == 0 {
        return true;
    }
    let notes = unsafe { std::slice::from_raw_parts_mut(notes, count) };
    if notes.iter().any(|note| {
        note.pitch > 127
            || note.velocity == 0
            || note.velocity > 127
            || note.midi_channel > 15
            || note.probability > 100
            || note.length_samples == 0
            || note.start_sample > u64::MAX - note.length_samples
    }) {
        return false;
    }
    notes.sort_by_key(|note| note.start_sample);
    let indices = unsafe { std::slice::from_raw_parts_mut(indices_by_end, count) };
    for (index, value) in indices.iter_mut().enumerate() {
        *value = index;
    }
    indices.sort_by_key(|&index| {
        notes[index]
            .start_sample
            .saturating_add(notes[index].length_samples)
    });
    true
}

/// Inserts or updates a legacy track-scoped note in the caller's spare slot.
/// Returns the new note count, -1 for no change, or -2 for invalid input.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_note_upsert(
    notes: *mut ScheduledMidiNoteFfi,
    count: usize,
    capacity: usize,
    track_id: u32,
    pitch: u8,
    velocity: u8,
    start_sample: u64,
    length_samples: u64,
) -> i64 {
    if notes.is_null()
        || count > 100_000
        || capacity < count
        || capacity > 100_000
        || !valid_upsert_fields(pitch, velocity, start_sample, length_samples)
    {
        return INVALID;
    }
    let notes = unsafe { std::slice::from_raw_parts_mut(notes, capacity) };
    if let Some(note) = notes[..count].iter_mut().find(|note| {
        note.track_id == track_id
            && note.pitch == pitch
            && note.midi_channel == 0
            && note.start_sample == start_sample
            && note.region_id == 0
    }) {
        if note.velocity == velocity && note.length_samples == length_samples {
            return UNCHANGED;
        }
        note.velocity = velocity;
        note.length_samples = length_samples;
        return count as i64;
    }
    if count == 100_000 {
        return INVALID;
    }
    notes[count] = ScheduledMidiNoteFfi {
        track_id,
        pitch,
        velocity,
        midi_channel: 0,
        articulation_id: 0,
        start_sample,
        length_samples,
        probability: 100,
        region_id: 0,
        volta: 0,
    };
    (count + 1) as i64
}

pub type ScheduledMidiEventCallback = unsafe extern "C" fn(
    context: *mut std::ffi::c_void,
    note: *const ScheduledMidiNoteFfi,
    sample_offset: u64,
    note_off: u8,
);

fn probability_passes(note: &ScheduledMidiNoteFfi, pass: u64) -> bool {
    if note.probability >= 100 {
        return true;
    }
    if note.probability == 0 {
        return false;
    }
    let mut value = note.start_sample
        ^ (u64::from(note.track_id) << 32)
        ^ (u64::from(note.region_id) << 7)
        ^ (u64::from(note.pitch) << 24)
        ^ (u64::from(note.midi_channel) << 16)
        ^ pass.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^= value >> 31;
    value % 100 < u64::from(note.probability)
}

/// Selects scheduled MIDI note events for one audio block. Dispatch remains
/// in the host because it targets native Track instances; range search,
/// probability, reconciliation, and boundary rules are implemented here.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_schedule_block(
    notes: *const ScheduledMidiNoteFfi,
    note_count: usize,
    indices_by_end: *const usize,
    end_count: usize,
    playhead: u64,
    frames: u32,
    playback_active: u8,
    reconcile: u8,
    pass: u64,
    context: *mut std::ffi::c_void,
    callback: Option<ScheduledMidiEventCallback>,
) {
    let Some(callback) = callback else { return };
    if playback_active == 0
        || frames == 0
        || note_count == 0
        || notes.is_null()
        || (end_count != 0 && indices_by_end.is_null())
    {
        return;
    }
    let Some(block_end) = playhead.checked_add(u64::from(frames)) else {
        return;
    };
    let notes = unsafe { std::slice::from_raw_parts(notes, note_count) };
    let end_indices = if end_count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(indices_by_end, end_count) }
    };
    if end_indices.iter().any(|&index| index >= notes.len()) {
        return;
    }
    schedule_sorted_midi(
        notes,
        end_indices,
        None,
        playhead..block_end,
        if reconcile != 0 {
            MidiChase::All
        } else {
            MidiChase::None
        },
        pass,
        |note, offset, off| unsafe { callback(context, note, offset, u8::from(off)) },
    );
}

fn scheduled_note_end(note: &ScheduledMidiNoteFfi) -> u64 {
    note.start_sample.saturating_add(note.length_samples)
}

/// Schedules a validated pair of sorted indices. Store snapshots also supply
/// an interval index so a seek does not scan the whole preceding arrangement.
pub(crate) enum MidiChase<'a> {
    None,
    All,
    Tracks(&'a [u32]),
}

impl MidiChase<'_> {
    fn includes(&self, track_id: u32) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Tracks(tracks) => tracks.contains(&track_id),
        }
    }
}

fn schedule_sorted_midi(
    notes: &[ScheduledMidiNoteFfi],
    end_indices: &[usize],
    chase_index: Option<&[u64]>,
    block: std::ops::Range<u64>,
    chase_mode: MidiChase<'_>,
    pass: u64,
    mut emit: impl FnMut(&ScheduledMidiNoteFfi, u64, bool),
) {
    let playhead = block.start;
    let block_end = block.end;
    if block.is_empty() {
        return;
    }

    let first_note = notes.partition_point(|note| note.start_sample < playhead);
    if !matches!(chase_mode, MidiChase::None | MidiChase::Tracks([])) {
        let mut chase = |note: &ScheduledMidiNoteFfi| {
            if chase_mode.includes(note.track_id) && probability_passes(note, pass) {
                emit(note, 0, false);
            }
        };
        if let Some(index) = chase_index {
            visit_chased_notes(notes, index, first_note, playhead, &mut chase);
        } else {
            for note in &notes[..first_note] {
                if scheduled_note_end(note) > playhead {
                    chase(note);
                }
            }
        }
    }

    let first_end =
        end_indices.partition_point(|&index| scheduled_note_end(&notes[index]) < playhead);
    let mut starts = notes[first_note..]
        .iter()
        .take_while(|note| note.start_sample < block_end)
        .peekable();
    let mut ends = end_indices[first_end..]
        .iter()
        .map(|&index| &notes[index])
        .take_while(|note| scheduled_note_end(note) < block_end)
        .peekable();

    // The callback updates held-note and articulation state before the
    // plugin buffer is sorted. Deliver events in time order here as well,
    // releasing an old note before retriggering the same pitch.
    loop {
        let (note, sample, is_off) = match (starts.peek(), ends.peek()) {
            (Some(start), Some(end)) if start.start_sample < scheduled_note_end(end) => {
                let note = starts.next().unwrap();
                (note, note.start_sample, false)
            }
            (_, Some(_)) => {
                let note = ends.next().unwrap();
                (note, scheduled_note_end(note), true)
            }
            (Some(_), None) => {
                let note = starts.next().unwrap();
                (note, note.start_sample, false)
            }
            (None, None) => break,
        };
        // Only reconciled tracks have already released their voices at
        // this boundary. Keep Note Offs on every other track.
        if !(is_off && sample == playhead && chase_mode.includes(note.track_id))
            && probability_passes(note, pass)
        {
            emit(note, sample - playhead, is_off);
        }
    }
}

/// Applies the native MIDI range edit in place. `operation` is 0=remove,
/// 1=transpose and 2=move. Returns the resulting note count, UNCHANGED, or
/// INVALID. The input layout is shared with the C++ ScheduledMidiNote ABI.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_edit_range(
    notes: *mut ScheduledMidiNoteFfi,
    count: usize,
    track_id: u32,
    start_sample: u64,
    end_sample: u64,
    operation: u32,
    amount: i64,
) -> i64 {
    if (count != 0 && notes.is_null()) || track_id == 0 || start_sample >= end_sample {
        return INVALID;
    }
    if (operation == 1 && !(-127..=127).contains(&amount)) || operation > 2 {
        return INVALID;
    }
    let notes = if count == 0 {
        &mut [][..]
    } else {
        unsafe { std::slice::from_raw_parts_mut(notes, count) }
    };
    let overlaps = |note: &ScheduledMidiNoteFfi| {
        note.track_id == track_id
            && note.start_sample < end_sample
            && note.start_sample.saturating_add(note.length_samples) > start_sample
    };
    let matched = notes.iter().filter(|note| overlaps(note)).count();
    if matched == 0 {
        return UNCHANGED;
    }

    if operation == 1 {
        for note in notes.iter().filter(|note| overlaps(note)) {
            let pitch = i64::from(note.pitch) + amount;
            if !(0..=127).contains(&pitch) {
                return INVALID;
            }
        }
    } else if operation == 2 {
        for note in notes.iter().filter(|note| overlaps(note)) {
            let valid = if amount < 0 {
                note.start_sample
                    .checked_sub(amount.unsigned_abs())
                    .is_some()
            } else {
                note.start_sample.checked_add(amount as u64).is_some()
            };
            if !valid {
                return INVALID;
            }
        }
    }

    if operation == 0 {
        let mut kept = 0;
        for read in 0..notes.len() {
            if !overlaps(&notes[read]) {
                if kept != read {
                    notes[kept] = notes[read];
                }
                kept += 1;
            }
        }
        return kept as i64;
    }
    for note in notes.iter_mut().filter(|note| overlaps(note)) {
        if operation == 1 {
            note.pitch = (i64::from(note.pitch) + amount) as u8;
        } else if amount < 0 {
            note.start_sample -= amount.unsigned_abs();
        } else {
            note.start_sample += amount as u64;
        }
    }
    count as i64
}

/// # Safety
/// `store` must be null or a handle returned by
/// `hirari_midi_snapshot_store_create` that is still alive.
unsafe fn store_ref<'a>(store: *mut c_void) -> Option<&'a MidiSnapshotStore> {
    unsafe { store.cast::<MidiSnapshotStore>().as_ref() }
}

/// Copies the published note list. Returns the current count, which is larger
/// than `capacity` when the caller has to grow and retry; a null `output` is
/// the count query.
///
/// # Safety
/// `output` must be writable for `capacity` notes.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_snapshot_copy(
    store: *const c_void,
    output: *mut ScheduledMidiNoteFfi,
    capacity: usize,
) -> usize {
    let Some(store) = (unsafe { store.cast::<MidiSnapshotStore>().as_ref() }) else {
        return 0;
    };
    let notes = store.snapshot_notes();
    if output.is_null() || capacity < notes.len() {
        return notes.len();
    }
    if !notes.is_empty() {
        unsafe { std::ptr::copy_nonoverlapping(notes.as_ptr(), output, notes.len()) };
    }
    notes.len()
}

/// Hands the published note list to the caller in a buffer this side owns so
/// no caller-specified capacity can size a foreign resize. Returns null, and
/// leaves `count` at zero, for an empty list or an unknown store.
///
/// # Safety
/// `count` must be null or writable for one `usize`.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_snapshot_take(
    store: *const c_void,
    count: *mut usize,
) -> *mut ScheduledMidiNoteFfi {
    if let Some(count) = unsafe { count.as_mut() } {
        *count = 0;
    }
    let Some(store) = (unsafe { store.cast::<MidiSnapshotStore>().as_ref() }) else {
        return std::ptr::null_mut();
    };
    let notes = store.snapshot_notes();
    if notes.is_empty() {
        return std::ptr::null_mut();
    }
    if let Some(count) = unsafe { count.as_mut() } {
        *count = notes.len();
    }
    Box::into_raw(notes.into_boxed_slice()).cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_snapshot_take_free(
    notes: *mut ScheduledMidiNoteFfi,
    count: usize,
) {
    if notes.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
            notes, count,
        )))
    };
}

/// Clears project history and publishes a project-scoped realtime snapshot as
/// one gated operation. Used by new-project and failed-load rollback so an
/// in-flight writer cannot leave an old-project history entry behind.
///
/// # Safety
/// `notes` must be readable for `count` entries; `undo` must be null or the
/// engine's live undo manager.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_reset_project_state(
    store: *mut c_void,
    notes: *const ScheduledMidiNoteFfi,
    count: usize,
    undo: *mut c_void,
) -> bool {
    let gate = MidiEditGateGuard::lock();
    unsafe { hirari_midi_notes_reset_project_state_locked(store, notes, count, undo, &gate) }
}

/// Reset native history and realtime notes without reacquiring the edit gate.
/// The guard keeps the caller's critical section alive while it updates any
/// Core-owned authoring mirrors after this function returns.
///
/// # Safety
/// `notes` must be readable for `count` entries; `undo` must be null or the
/// engine's live undo manager.
pub(crate) unsafe fn hirari_midi_notes_reset_project_state_locked(
    store: *mut c_void,
    notes: *const ScheduledMidiNoteFfi,
    count: usize,
    undo: *mut c_void,
    _gate: &MidiEditGateGuard,
) -> bool {
    let Some(store) = (unsafe { store_ref(store) }) else {
        unsafe { crate::undo_transaction::hirari_undo_manager_clear_locked(undo) };
        return false;
    };
    if count > 100_000 || (count > 0 && notes.is_null()) {
        return false;
    }
    let notes = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(notes, count) }.to_vec()
    };
    let _edit = store.edit.lock().unwrap_or_else(|error| error.into_inner());
    unsafe { crate::undo_transaction::hirari_undo_manager_clear_locked(undo) };
    // The restored project may already have installed its matching freeze
    // artifacts. Loading both halves is not an edit of those tracks.
    publish_snapshot(store, &notes, false).is_some()
}

/// Replaces the scheduled note list, rejecting a null store or more than
/// 100,000 notes, and records the "Replace MIDI Notes" history entry when
/// asked.
///
/// # Safety
/// `notes` must be readable for `count` entries.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_replace(
    store: *mut c_void,
    notes: *const ScheduledMidiNoteFfi,
    count: usize,
    record_undo: bool,
    undo: *mut c_void,
    log: *const c_void,
) -> bool {
    let mut entry_id = 0;
    unsafe {
        hirari_midi_notes_replace_with_entry_id(
            store,
            notes,
            count,
            record_undo,
            undo,
            log,
            &mut entry_id,
        )
    }
}

/// Replace variant that returns the exact history entry created or coalesced
/// by this publication. Zero means a no-op or an entry still inside a
/// transaction. Keeping identity in the registration critical section prevents
/// a concurrent unrelated edit from stealing the authoring sidecar.
///
/// # Safety
/// `notes` must be readable for `count` entries; `entry_id` must be null or
/// writable for one `u64`.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_replace_with_entry_id(
    store: *mut c_void,
    notes: *const ScheduledMidiNoteFfi,
    count: usize,
    record_undo: bool,
    undo: *mut c_void,
    log: *const c_void,
    entry_id: *mut u64,
) -> bool {
    if let Some(entry_id) = unsafe { entry_id.as_mut() } {
        *entry_id = 0;
    }
    let _gate = MIDI_EDIT_GATE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let Some(store) = (unsafe { store_ref(store) }) else {
        return false;
    };
    if count > 100_000 || (count > 0 && notes.is_null()) {
        return false;
    }
    let notes = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(notes, count) }.to_vec()
    };
    let mut published_entry_id = 0;
    let published = replace_notes(
        store,
        notes,
        record_undo,
        undo,
        log,
        &mut published_entry_id,
    );
    if published {
        if let Some(entry_id) = unsafe { entry_id.as_mut() } {
            *entry_id = published_entry_id;
        }
    }
    published
}

/// Republishes an unchanged native snapshot as an explicit undo anchor. The
/// authoring layer uses this for lyric/articulation-only edits whose meaningful
/// before/after state lives in its metadata sidecar rather than packed notes.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_replace_force_undo(
    store: *mut c_void,
    notes: *const ScheduledMidiNoteFfi,
    count: usize,
    undo: *mut c_void,
    log: *const c_void,
) -> bool {
    let mut entry_id = 0;
    unsafe {
        hirari_midi_notes_replace_force_undo_with_entry_id(
            store,
            notes,
            count,
            undo,
            log,
            &mut entry_id,
        )
    }
}

/// Force-undo variant returning the exact registered history identity.
///
/// # Safety
/// `notes` must be readable for `count` entries; `entry_id` must be null or
/// writable for one `u64`.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_replace_force_undo_with_entry_id(
    store: *mut c_void,
    notes: *const ScheduledMidiNoteFfi,
    count: usize,
    undo: *mut c_void,
    log: *const c_void,
    entry_id: *mut u64,
) -> bool {
    if let Some(entry_id) = unsafe { entry_id.as_mut() } {
        *entry_id = 0;
    }
    let _gate = MIDI_EDIT_GATE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let Some(store) = (unsafe { store_ref(store) }) else {
        return false;
    };
    if count > 100_000 || (count > 0 && notes.is_null()) {
        return false;
    }
    let notes = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(notes, count) }.to_vec()
    };
    let _edit = store.edit.lock().unwrap_or_else(|error| error.into_inner());
    let mut published_entry_id = 0;
    let published =
        replace_notes_locked(store, notes, true, true, undo, log, &mut published_entry_id);
    if published {
        if let Some(entry_id) = unsafe { entry_id.as_mut() } {
            *entry_id = published_entry_id;
        }
    }
    published
}

/// Applies a range edit (0=remove, 1=transpose, 2=move) to the published list
/// and republishes it with one history entry. Returns false when the edit is
/// rejected or the publication fails.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_edit_range(
    store: *mut c_void,
    track_id: u32,
    start_sample: u64,
    end_sample: u64,
    operation: u32,
    amount: i64,
    undo: *mut c_void,
    log: *const c_void,
) -> bool {
    let mut entry_id = 0;
    unsafe {
        hirari_midi_notes_edit_range_with_entry_id(
            store,
            track_id,
            start_sample,
            end_sample,
            operation,
            amount,
            undo,
            log,
            &mut entry_id,
        )
    }
}

/// Range-edit variant returning the exact registered history identity.
///
/// # Safety
/// `entry_id` must be null or writable for one `u64`.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_edit_range_with_entry_id(
    store: *mut c_void,
    track_id: u32,
    start_sample: u64,
    end_sample: u64,
    operation: u32,
    amount: i64,
    undo: *mut c_void,
    log: *const c_void,
    entry_id: *mut u64,
) -> bool {
    if let Some(entry_id) = unsafe { entry_id.as_mut() } {
        *entry_id = 0;
    }
    let _gate = MIDI_EDIT_GATE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let Some(store) = (unsafe { store_ref(store) }) else {
        return false;
    };
    let _edit = store.edit.lock().unwrap_or_else(|error| error.into_inner());
    let mut next = store.snapshot_notes();
    let edited = unsafe {
        hirari_midi_edit_range(
            next.as_mut_ptr(),
            next.len(),
            track_id,
            start_sample,
            end_sample,
            operation,
            amount,
        )
    };
    if edited < 0 {
        return false;
    }
    next.truncate(edited as usize);
    let mut published_entry_id = 0;
    let published =
        replace_notes_locked(store, next, true, false, undo, log, &mut published_entry_id);
    if published {
        if let Some(entry_id) = unsafe { entry_id.as_mut() } {
            *entry_id = published_entry_id;
        }
    }
    published
}

/// Inserts or updates a legacy track-scoped note and republishes the list with
/// one history entry. Invalid input and an unchanged note leave it untouched.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_upsert(
    store: *mut c_void,
    track_id: u32,
    pitch: u8,
    velocity: u8,
    start_sample: u64,
    length_samples: u64,
    undo: *mut c_void,
    log: *const c_void,
) {
    let _ = unsafe {
        hirari_midi_notes_upsert_checked(
            store,
            track_id,
            pitch,
            velocity,
            start_sample,
            length_samples,
            undo,
            log,
        )
    };
}

/// Checked store-level upsert used by the Rust control plane. Rejection occurs
/// before publication or history; an existing note can still be updated when
/// the store is at its 100,000-note capacity.
///
/// # Safety
/// `store` must be null or a live handle returned by
/// `hirari_midi_snapshot_store_create`.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_upsert_checked(
    store: *mut c_void,
    track_id: u32,
    pitch: u8,
    velocity: u8,
    start_sample: u64,
    length_samples: u64,
    undo: *mut c_void,
    log: *const c_void,
) -> MidiNoteUpsertResult {
    let mut entry_id = 0;
    unsafe {
        hirari_midi_notes_upsert_checked_with_entry_id(
            store,
            track_id,
            pitch,
            velocity,
            start_sample,
            length_samples,
            undo,
            log,
            &mut entry_id,
        )
    }
}

/// Checked upsert variant returning the exact registered history identity.
/// Unchanged and rejected upserts always report zero.
///
/// # Safety
/// `entry_id` must be null or writable for one `u64`.
#[no_mangle]
pub unsafe extern "C" fn hirari_midi_notes_upsert_checked_with_entry_id(
    store: *mut c_void,
    track_id: u32,
    pitch: u8,
    velocity: u8,
    start_sample: u64,
    length_samples: u64,
    undo: *mut c_void,
    log: *const c_void,
    entry_id: *mut u64,
) -> MidiNoteUpsertResult {
    if let Some(entry_id) = unsafe { entry_id.as_mut() } {
        *entry_id = 0;
    }
    let _gate = MIDI_EDIT_GATE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let Some(store) = (unsafe { store_ref(store) }) else {
        return MidiNoteUpsertResult::Rejected;
    };
    if !valid_upsert_fields(pitch, velocity, start_sample, length_samples) {
        return MidiNoteUpsertResult::Rejected;
    }
    let _edit = store.edit.lock().unwrap_or_else(|error| error.into_inner());
    let mut next = store.snapshot_notes();
    let result = upsert_note(
        &mut next,
        track_id,
        pitch,
        velocity,
        start_sample,
        length_samples,
    );
    if result == MidiNoteUpsertResult::Unchanged {
        return result;
    }
    let mut published_entry_id = 0;
    if result == MidiNoteUpsertResult::Rejected
        || !replace_notes_locked(store, next, true, false, undo, log, &mut published_entry_id)
    {
        return MidiNoteUpsertResult::Rejected;
    }
    if let Some(entry_id) = unsafe { entry_id.as_mut() } {
        *entry_id = published_entry_id;
    }
    MidiNoteUpsertResult::Accepted
}

#[path = "midi_note_edit_packed.rs"]
mod packed;
pub use packed::*;

#[cfg(test)]
#[path = "midi_note_edit_packed_note_tests.rs"]
mod packed_note_tests;

#[cfg(test)]
#[path = "midi_note_edit_host_tests.rs"]
mod edit_host_tests;
