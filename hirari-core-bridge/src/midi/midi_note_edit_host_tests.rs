use super::*;
use crate::undo_transaction::{
    hirari_undo_manager_apply_and_invoke, hirari_undo_manager_commit, hirari_undo_manager_create,
    hirari_undo_manager_destroy, hirari_undo_manager_register_native_callback,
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
        volta: 0,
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
fn failed_history_registration_rolls_back_the_published_snapshot() {
    let store = hirari_midi_snapshot_store_create();
    let first = [note(1, 60, 0)];
    let second = [note(1, 64, 0)];
    unsafe {
        assert!(hirari_midi_notes_replace(
            store,
            first.as_ptr(),
            first.len(),
            false,
            std::ptr::null_mut(),
            std::ptr::null()
        ));
        assert!(!hirari_midi_notes_replace(
            store,
            second.as_ptr(),
            second.len(),
            true,
            std::ptr::null_mut(),
            std::ptr::null()
        ));
        assert_eq!(published(store), first);
        hirari_midi_snapshot_store_destroy(store);
    }
}

#[test]
fn identical_reordered_replacement_does_not_create_undo_history() {
    let store = hirari_midi_snapshot_store_create();
    let undo = hirari_undo_manager_create(8, 0);
    let notes = [note(1, 64, 960), note(1, 60, 0)];
    unsafe {
        assert!(hirari_midi_notes_replace(
            store,
            notes.as_ptr(),
            notes.len(),
            false,
            std::ptr::null_mut(),
            std::ptr::null()
        ));
        assert!(hirari_midi_notes_replace(
            store,
            notes.as_ptr(),
            notes.len(),
            true,
            undo,
            std::ptr::null()
        ));
        assert_eq!(hirari_undo_manager_undo_count(undo), 0);
        assert_eq!(published(store), [note(1, 60, 0), note(1, 64, 960)]);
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

struct BlockingUndoContext {
    entered: std::sync::mpsc::Sender<()>,
    release: std::sync::mpsc::Receiver<()>,
}

unsafe extern "C" fn blocking_undo_callback(context: *mut std::ffi::c_void) {
    let context = unsafe { &*(context as *const BlockingUndoContext) };
    context.entered.send(()).unwrap();
    context.release.recv().unwrap();
}

unsafe extern "C" fn noop_native_callback(_: *mut std::ffi::c_void) {}

#[test]
fn undo_callback_holds_the_midi_gate_until_replay_finishes() {
    use std::sync::mpsc;
    use std::time::Duration;

    let store = hirari_midi_snapshot_store_create();
    let undo = hirari_undo_manager_create(8, 0);
    let first = [note(1, 60, 0)];
    unsafe {
        assert!(hirari_midi_notes_replace(
            store,
            first.as_ptr(),
            first.len(),
            false,
            std::ptr::null_mut(),
            std::ptr::null()
        ));
    }

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let context = Box::into_raw(Box::new(BlockingUndoContext {
        entered: entered_tx,
        release: release_rx,
    }));
    let undo_callback = unsafe {
        hirari_undo_manager_register_native_callback(
            undo,
            context.cast(),
            Some(blocking_undo_callback),
            Some(noop_native_callback),
        )
    };
    let redo_callback = unsafe {
        hirari_undo_manager_register_native_callback(
            undo,
            std::ptr::null_mut(),
            Some(noop_native_callback),
            Some(noop_native_callback),
        )
    };
    unsafe {
        assert!(hirari_undo_manager_commit(
            undo,
            b"blocking replay".as_ptr(),
            15,
            undo_callback,
            redo_callback,
            false,
            false
        ));
    }

    let undo_address = undo as usize;
    let undo_worker = std::thread::spawn(move || unsafe {
        hirari_undo_manager_apply_and_invoke(undo_address as *mut std::ffi::c_void, false)
    });
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("undo callback must start");

    let store_address = store as usize;
    let undo_address = undo as usize;
    let (writer_tx, writer_rx) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        let result = unsafe {
            hirari_midi_notes_upsert_checked(
                store_address as *mut std::ffi::c_void,
                1,
                64,
                100,
                480,
                480,
                undo_address as *mut std::ffi::c_void,
                std::ptr::null(),
            )
        };
        writer_tx.send(result).unwrap();
    });
    assert!(
        writer_rx.recv_timeout(Duration::from_millis(200)).is_err(),
        "MIDI writer must wait for the undo callback"
    );

    release_tx.send(()).unwrap();
    assert!(undo_worker.join().unwrap());
    assert_eq!(writer.join().unwrap(), ());
    assert_eq!(writer_rx.recv().unwrap(), MidiNoteUpsertResult::Accepted);
    unsafe {
        assert_eq!(published(store).len(), 2);
        assert_eq!(hirari_undo_manager_undo_count(undo), 1);
        hirari_undo_manager_destroy(undo);
        hirari_midi_snapshot_store_destroy(store);
        drop(Box::from_raw(context));
    }
}

#[test]
fn locked_project_reset_excludes_writers_until_the_authoring_mirror_is_cleared() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::Duration;

    let store = hirari_midi_snapshot_store_create();
    let old = [note(1, 60, 0)];
    unsafe {
        assert!(hirari_midi_notes_replace(
            store,
            old.as_ptr(),
            old.len(),
            false,
            std::ptr::null_mut(),
            std::ptr::null()
        ));
    }

    let gate = MidiEditGateGuard::lock();
    unsafe {
        assert!(hirari_midi_notes_reset_project_state_locked(
            store,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            &gate,
        ));
    }
    assert!(published(store).is_empty());

    // Model the Core-owned mirror update that follows the native reset. A
    // publisher must not observe the reset without also observing this update.
    let authoring_cleared = Arc::new(AtomicBool::new(false));
    let store_address = store as usize;
    let (started_tx, started_rx) = mpsc::channel();
    let (finished_tx, finished_rx) = mpsc::channel();
    let writer = std::thread::spawn({
        let authoring_cleared = Arc::clone(&authoring_cleared);
        move || {
            let candidate = [note(1, 64, 480)];
            started_tx.send(()).unwrap();
            let published = unsafe {
                hirari_midi_snapshot_store_publish(
                    store_address as *mut std::ffi::c_void,
                    candidate.as_ptr(),
                    candidate.len(),
                )
            };
            finished_tx
                .send((published, authoring_cleared.load(Ordering::Acquire)))
                .unwrap();
        }
    });
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("MIDI writer must start");
    assert!(
        finished_rx
            .recv_timeout(Duration::from_millis(200))
            .is_err(),
        "MIDI writer must wait for the project reset gate"
    );

    authoring_cleared.store(true, Ordering::Release);
    drop(gate);
    let (publish_ok, observed_authoring_cleared) = finished_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("MIDI writer must finish after the reset gate is released");
    assert!(publish_ok);
    assert!(observed_authoring_cleared);
    writer.join().unwrap();
    assert_eq!(published(store), [note(1, 64, 480)]);
    unsafe { hirari_midi_snapshot_store_destroy(store) };
}

#[test]
fn concurrent_checked_upserts_preserve_every_note_and_history_entry() {
    const WRITERS: usize = 8;
    const NOTES_PER_WRITER: usize = 16;
    let store = hirari_midi_snapshot_store_create();
    let undo = hirari_undo_manager_create(WRITERS * NOTES_PER_WRITER + 1, 0);
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(WRITERS));
    let store_address = store as usize;
    let undo_address = undo as usize;
    let mut workers = Vec::with_capacity(WRITERS);
    for writer in 0..WRITERS {
        let barrier = std::sync::Arc::clone(&barrier);
        workers.push(std::thread::spawn(move || {
            let store = store_address as *mut std::ffi::c_void;
            let undo = undo_address as *mut std::ffi::c_void;
            barrier.wait();
            for index in 0..NOTES_PER_WRITER {
                let pitch = (writer * NOTES_PER_WRITER + index) as u8;
                let result = unsafe {
                    hirari_midi_notes_upsert_checked(
                        store,
                        1,
                        pitch,
                        100,
                        (index as u64) * 480,
                        480,
                        undo,
                        std::ptr::null(),
                    )
                };
                assert_eq!(result, MidiNoteUpsertResult::Accepted);
            }
        }));
    }
    for worker in workers {
        worker.join().unwrap();
    }
    unsafe {
        assert_eq!(published(store).len(), WRITERS * NOTES_PER_WRITER);
        assert_eq!(
            hirari_undo_manager_undo_count(undo),
            WRITERS * NOTES_PER_WRITER
        );
        for remaining in (0..WRITERS * NOTES_PER_WRITER).rev() {
            assert!(hirari_undo_manager_apply_and_invoke(undo, false));
            assert_eq!(published(store).len(), remaining);
        }
        hirari_undo_manager_destroy(undo);
        hirari_midi_snapshot_store_destroy(store);
    }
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
