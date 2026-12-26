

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

#[path = "../midi_note_edit_packed.rs"]
mod packed;
pub use packed::*;

#[cfg(test)]
#[path = "../midi_note_edit_packed_note_tests.rs"]
mod packed_note_tests;

#[cfg(test)]
#[path = "../midi_note_edit_host_tests.rs"]
mod edit_host_tests;
