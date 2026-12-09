//! MIDI note snapshot store, split out of midi_note_edit.rs. The three-slot
//! lock-free reader protocol lives here; FFI bindings in the parent use it.
use super::*;

#[derive(Default)]
pub(crate) struct MidiSnapshot {
    notes_by_start: Vec<ScheduledMidiNoteFfi>,
    indices_by_end: Vec<usize>,
    chase_max_end: Vec<u64>,
}

/// One maximum end per median node of the start-sorted note array. Each
/// subtree occupies a contiguous slice, with its root at that slice's median.
fn build_chase_index(notes: &[ScheduledMidiNoteFfi], max_end: &mut [u64]) -> u64 {
    let middle = notes.len() / 2;
    let Some(note) = notes.get(middle) else {
        return 0;
    };
    let (left, root_right) = max_end.split_at_mut(middle);
    let (root, right) = root_right.split_first_mut().unwrap();
    *root = scheduled_note_end(note)
        .max(build_chase_index(&notes[..middle], left))
        .max(build_chase_index(&notes[middle + 1..], right));
    *root
}

/// Emits overlapping notes in start order and skips whole expired subtrees.
/// Tree depth is logarithmic, including at the maximum published note count.
pub(super) fn visit_chased_notes(
    notes: &[ScheduledMidiNoteFfi],
    max_end: &[u64],
    started: usize,
    playhead: u64,
    emit: &mut impl FnMut(&ScheduledMidiNoteFfi),
) {
    let middle = notes.len() / 2;
    if started == 0 || max_end[middle] <= playhead {
        return;
    }
    visit_chased_notes(
        &notes[..middle],
        &max_end[..middle],
        started.min(middle),
        playhead,
        emit,
    );
    if started > middle {
        let note = &notes[middle];
        if scheduled_note_end(note) > playhead {
            emit(note);
        }
        visit_chased_notes(
            &notes[middle + 1..],
            &max_end[middle + 1..],
            started - middle - 1,
            playhead,
            emit,
        );
    }
}

pub(crate) struct PinnedMidiSnapshot<'a> {
    store: &'a MidiSnapshotStore,
    view: MidiSnapshotView,
}

impl PinnedMidiSnapshot<'_> {
    fn track_notes(&self, track_id: u32) -> impl Iterator<Item = &ScheduledMidiNoteFfi> {
        let snapshot = unsafe { &*self.store.slots[self.view.slot].get() };
        snapshot
            .notes_by_start
            .iter()
            .filter(move |note| note.track_id == track_id)
    }

    /// The caller holds the edit gate through the freeze publication.
    pub(crate) fn track_is_current(&self, track_id: u32) -> bool {
        if self.revision() == self.store.revision.load(Ordering::Acquire) {
            return true;
        }
        self.store
            .pin_snapshot()
            .is_some_and(|current| self.track_notes(track_id).eq(current.track_notes(track_id)))
    }

    pub(crate) fn track_end(&self, track_id: u32) -> u64 {
        let snapshot = unsafe { &*self.store.slots[self.view.slot].get() };
        snapshot
            .indices_by_end
            .iter()
            .rev()
            .map(|&index| &snapshot.notes_by_start[index])
            .find(|note| note.track_id == track_id)
            .map_or(0, scheduled_note_end)
    }

    pub(crate) fn revision(&self) -> u64 {
        self.view.revision
    }

    pub(crate) fn schedule(
        &self,
        block: std::ops::Range<u64>,
        chase: MidiChase<'_>,
        pass: u64,
        emit: impl FnMut(&ScheduledMidiNoteFfi, u64, bool),
    ) {
        // The reader count keeps this immutable slot alive until Drop.
        let snapshot = unsafe { &*self.store.slots[self.view.slot].get() };
        schedule_sorted_midi(
            &snapshot.notes_by_start,
            &snapshot.indices_by_end,
            Some(&snapshot.chase_max_end),
            block,
            chase,
            pass,
            emit,
        );
    }
}

impl Drop for PinnedMidiSnapshot<'_> {
    fn drop(&mut self) {
        self.store.release(self.view.slot);
    }
}

pub(crate) struct MidiSnapshotStore {
    slots: [UnsafeCell<MidiSnapshot>; 3],
    active: AtomicUsize,
    readers: [AtomicUsize; 3],
    pub(crate) revision: AtomicU64,
    host: std::sync::atomic::AtomicPtr<c_void>,
    writer: Mutex<()>,
    // Serializes the read-modify-publish sequence of one note edit, as the
    // engine's control-side mutex did. Plain snapshots do not take it.
    pub(crate) edit: Mutex<()>,
}

// Writers mutate only an inactive slot whose reader count is zero. Readers
// increment before inspecting the revision and never touch the vectors until
// the active slot and revision are confirmed stable.
unsafe impl Send for MidiSnapshotStore {}
unsafe impl Sync for MidiSnapshotStore {}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MidiSnapshotView {
    pub notes: *const ScheduledMidiNoteFfi,
    pub note_count: usize,
    pub indices_by_end: *const usize,
    pub end_count: usize,
    pub slot: usize,
    pub revision: u64,
}
const _: () = assert!(std::mem::size_of::<MidiSnapshotView>() == 48);

impl MidiSnapshotStore {
    pub(crate) fn new() -> Self {
        Self {
            slots: std::array::from_fn(|_| UnsafeCell::new(MidiSnapshot::default())),
            active: AtomicUsize::new(0),
            readers: std::array::from_fn(|_| AtomicUsize::new(0)),
            revision: AtomicU64::new(0),
            host: std::sync::atomic::AtomicPtr::new(std::ptr::null_mut()),
            writer: Mutex::new(()),
            edit: Mutex::new(()),
        }
    }

    pub(crate) fn bind_engine(&self, host: *mut c_void) {
        self.host.store(host, Ordering::Release);
    }

    pub(crate) fn invalidate_freezes(&self, tracks: &[u32]) {
        let host = self.host.load(Ordering::Acquire);
        if !host.is_null() && !tracks.is_empty() {
            // The engine owns this store and outlives its mutation calls.
            unsafe { &*host.cast::<crate::HirariUnifiedEngine>() }.invalidate_midi_freezes(tracks);
        }
    }

    fn publish(&self, snapshot: MidiSnapshot, inspect_changes: bool) -> Vec<u32> {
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
            thread::yield_now();
        };
        let changed = if inspect_changes && !self.host.load(Ordering::Acquire).is_null() {
            let previous = unsafe { &*self.slots[active].get() };
            changed_tracks(&previous.notes_by_start, &snapshot.notes_by_start)
        } else {
            Vec::new()
        };
        self.revision.fetch_add(1, Ordering::AcqRel);
        unsafe { *self.slots[slot].get() = snapshot };
        self.active.store(slot, Ordering::Release);
        self.revision.fetch_add(1, Ordering::Release);
        changed
    }

    pub(crate) fn pin(&self) -> Option<MidiSnapshotView> {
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
                let snapshot = unsafe { &*self.slots[slot].get() };
                return Some(MidiSnapshotView {
                    notes: snapshot.notes_by_start.as_ptr(),
                    note_count: snapshot.notes_by_start.len(),
                    indices_by_end: snapshot.indices_by_end.as_ptr(),
                    end_count: snapshot.indices_by_end.len(),
                    slot,
                    revision: after,
                });
            }
            self.readers[slot].fetch_sub(1, Ordering::Release);
        }
        None
    }

    pub(crate) fn pin_snapshot(&self) -> Option<PinnedMidiSnapshot<'_>> {
        Some(PinnedMidiSnapshot {
            store: self,
            view: self.pin()?,
        })
    }

    pub(crate) fn release(&self, slot: usize) {
        if let Some(readers) = self.readers.get(slot) {
            readers.fetch_sub(1, Ordering::Release);
        }
    }

    /// Copies the published notes out of the stable slot. The engine's control
    /// path waited for a pin rather than failing, so this retries the same way.
    pub(crate) fn snapshot_notes(&self) -> Vec<ScheduledMidiNoteFfi> {
        let view = loop {
            if let Some(view) = self.pin() {
                break view;
            }
            thread::yield_now();
        };
        let notes = if view.note_count == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(view.notes, view.note_count) }.to_vec()
        };
        self.release(view.slot);
        notes
    }
}

fn changed_tracks(before: &[ScheduledMidiNoteFfi], after: &[ScheduledMidiNoteFfi]) -> Vec<u32> {
    use std::collections::HashMap;
    if before == after {
        return Vec::new();
    }
    let group = |notes: &[ScheduledMidiNoteFfi]| {
        let mut tracks: HashMap<u32, Vec<ScheduledMidiNoteFfi>> = HashMap::new();
        for note in notes {
            tracks.entry(note.track_id).or_default().push(*note);
        }
        tracks
    };
    let mut before = group(before);
    let mut changed = Vec::new();
    for (track, notes) in group(after) {
        if before.remove(&track).as_ref() != Some(&notes) {
            changed.push(track);
        }
    }
    changed.extend(before.into_keys());
    changed
}

/// Builds and publishes one immutable note snapshot, applying the same
/// validation and ordering the standalone publish entry point used.
pub(crate) fn publish_snapshot(
    store: &MidiSnapshotStore,
    notes: &[ScheduledMidiNoteFfi],
    inspect_changes: bool,
) -> Option<Vec<u32>> {
    if notes.len() > 100_000 {
        return None;
    }
    let mut notes_by_start = notes.to_vec();
    let mut indices_by_end = vec![0; notes_by_start.len()];
    if !unsafe {
        hirari_midi_snapshot_build(
            notes_by_start.as_mut_ptr(),
            notes_by_start.len(),
            indices_by_end.as_mut_ptr(),
            indices_by_end.len(),
        )
    } {
        return None;
    }
    let mut chase_max_end = vec![0; notes_by_start.len()];
    build_chase_index(&notes_by_start, &mut chase_max_end);
    Some(store.publish(
        MidiSnapshot {
            notes_by_start,
            indices_by_end,
            chase_max_end,
        },
        inspect_changes,
    ))
}

/// Replays one history snapshot under the same edit mutex the forward path
/// held. The native undo/redo lambdas published through that lock.
pub(crate) fn replay_snapshot(store: *const MidiSnapshotStore, notes: &[ScheduledMidiNoteFfi]) {
    let _edit = unsafe { &*store }
        .edit
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let store = unsafe { &*store };
    if let Some(changed) = publish_snapshot(store, notes, true) {
        store.invalidate_freezes(&changed);
    }
}
