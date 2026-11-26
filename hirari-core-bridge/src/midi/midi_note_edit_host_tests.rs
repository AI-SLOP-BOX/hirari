use super::*;
use crate::undo_transaction::{
    hirari_undo_manager_apply_and_invoke, hirari_undo_manager_create, hirari_undo_manager_destroy,
    hirari_undo_manager_undo_count,
};

fn note(track_id: u32, pitch: u8, start_sample: u64) -> ScheduledMidiNoteFfi {
    ScheduledMidiNoteFfi {
        track_id,
        pitch,
        velocity: 100,
        midi_channel: 0,
        articulation_id: 0,
        start_sample,
        length_samples: 480,
        probability: 100,
        region_id: 0,
    }
}

fn published(store: *mut c_void) -> Vec<ScheduledMidiNoteFfi> {
    let count = unsafe { hirari_midi_notes_snapshot_copy(store, std::ptr::null_mut(), 0) };
    let mut notes = vec![ScheduledMidiNoteFfi::default(); count];
    let copied = unsafe { hirari_midi_notes_snapshot_copy(store, notes.as_mut_ptr(), notes.len()) };
    notes.truncate(copied);
    notes
}

#[test]
fn snapshot_take_hands_the_published_list_over_once() {
    let store = hirari_midi_snapshot_store_create();
    let notes = [note(1, 60, 0), note(2, 64, 960)];
    unsafe {
        assert!(hirari_midi_notes_replace(
            store,
            notes.as_ptr(),
            notes.len(),
            false,
            std::ptr::null_mut(),
            std::ptr::null()
        ));
    }
    let mut count = 0usize;
    let taken = unsafe { hirari_midi_notes_snapshot_take(store, &mut count) };
    assert!(!taken.is_null());
    assert_eq!(count, 2);
    assert_eq!(unsafe { std::slice::from_raw_parts(taken, count) }, &notes);
    unsafe { hirari_midi_notes_snapshot_take_free(taken, count) };
    let mut again = 9usize;
    assert!(unsafe { hirari_midi_notes_snapshot_take(std::ptr::null(), &mut again) }.is_null());
    assert_eq!(again, 0);
    unsafe { hirari_midi_snapshot_store_destroy(store) };
}

#[test]
fn replace_publishes_and_undo_replays_the_previous_list() {
    let store = hirari_midi_snapshot_store_create();
    let undo = hirari_undo_manager_create(8, 300);
    let first = [note(1, 60, 0), note(1, 64, 480)];
    let second = [note(1, 60, 0), note(1, 64, 480), note(2, 67, 960)];
    unsafe {
        assert!(hirari_midi_notes_replace(
            store,
            first.as_ptr(),
            first.len(),
            false,
            std::ptr::null_mut(),
            std::ptr::null()
        ));
        assert_eq!(published(store), first);
        assert!(hirari_midi_notes_replace(
            store,
            second.as_ptr(),
            second.len(),
            true,
            undo,
            std::ptr::null()
        ));
        assert_eq!(published(store), second);
        assert!(hirari_undo_manager_apply_and_invoke(undo, false));
        assert_eq!(published(store), first);
        assert!(hirari_undo_manager_apply_and_invoke(undo, true));
        assert_eq!(published(store), second);
        hirari_undo_manager_destroy(undo);
        hirari_midi_snapshot_store_destroy(store);
    }
}

#[test]
fn range_removal_and_upsert_each_publish_one_history_entry() {
    let store = hirari_midi_snapshot_store_create();
    let undo = hirari_undo_manager_create(8, 300);
    let base = [note(1, 60, 0), note(1, 62, 1000), note(2, 64, 2000)];
    unsafe {
        assert!(hirari_midi_notes_replace(
            store,
            base.as_ptr(),
            base.len(),
            true,
            undo,
            std::ptr::null()
        ));
        assert!(hirari_midi_notes_edit_range(
            store,
            1,
            0,
            500,
            0,
            0,
            undo,
            std::ptr::null()
        ));
        assert_eq!(published(store), [note(1, 62, 1000), note(2, 64, 2000)]);
        hirari_midi_notes_upsert(store, 1, 72, 100, 4000, 480, undo, std::ptr::null());
        assert_eq!(published(store).len(), 3);
        // An identical upsert leaves both the list and the history alone.
        hirari_midi_notes_upsert(store, 1, 72, 100, 4000, 480, undo, std::ptr::null());
        assert_eq!(hirari_undo_manager_undo_count(undo), 3);
        assert!(hirari_undo_manager_apply_and_invoke(undo, false));
        assert_eq!(published(store).len(), 2);
        assert!(hirari_undo_manager_apply_and_invoke(undo, false));
        assert_eq!(published(store), base);
        hirari_undo_manager_destroy(undo);
        hirari_midi_snapshot_store_destroy(store);
    }
}

#[test]
fn raw_upsert_updates_at_full_capacity_and_rejects_invalid_velocity() {
    let mut notes = (0..100_000)
        .map(|index| note(1, 60, index * 480))
        .collect::<Vec<_>>();
    let count = notes.len();
    let edited = unsafe {
        hirari_midi_note_upsert(
            notes.as_mut_ptr(),
            count,
            count,
            1,
            60,
            127,
            (count as u64 - 1) * 480,
            960,
        )
    };
    assert_eq!(edited, count as i64);
    assert_eq!(notes[count - 1].velocity, 127);
    assert_eq!(notes[count - 1].length_samples, 960);
    assert_eq!(
        unsafe { hirari_midi_note_upsert(notes.as_mut_ptr(), count, count, 1, 60, 128, 0, 480,) },
        INVALID
    );
    assert_eq!(notes[0].velocity, 100);
}

#[test]
fn checked_upsert_distinguishes_acceptance_unchanged_and_capacity_rejection() {
    let store = hirari_midi_snapshot_store_create();
    let undo = hirari_undo_manager_create(8, 300);
    let notes = (0..100_000)
        .map(|index| note(1, 60, index * 480))
        .collect::<Vec<_>>();
    unsafe {
        assert!(hirari_midi_notes_replace(
            store,
            notes.as_ptr(),
            notes.len(),
            false,
            std::ptr::null_mut(),
            std::ptr::null()
        ));
        assert_eq!(
            hirari_midi_notes_upsert_checked(
                store,
                1,
                60,
                90,
                (notes.len() as u64 - 1) * 480,
                960,
                undo,
                std::ptr::null(),
            ),
            MidiNoteUpsertResult::Accepted
        );
        let depth = hirari_undo_manager_undo_count(undo);
        assert_eq!(
            hirari_midi_notes_upsert_checked(
                store,
                1,
                60,
                90,
                (notes.len() as u64 - 1) * 480,
                960,
                undo,
                std::ptr::null(),
            ),
            MidiNoteUpsertResult::Unchanged
        );
        assert_eq!(
            hirari_midi_notes_upsert_checked(
                store,
                1,
                61,
                90,
                100_000 * 480,
                480,
                undo,
                std::ptr::null(),
            ),
            MidiNoteUpsertResult::Rejected
        );
        assert_eq!(published(store).len(), 100_000);
        assert_eq!(hirari_undo_manager_undo_count(undo), depth);
        assert_eq!(
            hirari_midi_notes_upsert_checked(
                std::ptr::null_mut(),
                1,
                60,
                90,
                0,
                480,
                undo,
                std::ptr::null(),
            ),
            MidiNoteUpsertResult::Rejected
        );
        hirari_undo_manager_destroy(undo);
        hirari_midi_snapshot_store_destroy(store);
    }
}
