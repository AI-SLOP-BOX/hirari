//! Rust-side entry points for the MIDI-note edits the C++ engine and its
//! `AudioEngine` wrapper used to relay. The note store, its range edits and
//! the packed wire format are Rust-owned; only the store handle it renders
//! with crosses back here.

use crate::midi_expression_playback::{hirari_midi_expression_store_publish, PlaybackExpression};
use std::ffi::c_void;

use crate::midi_note_edit::{
    hirari_midi_notes_edit_range, hirari_midi_notes_pack,
    hirari_midi_notes_replace_force_undo_with_entry_id, hirari_midi_notes_replace_with_entry_id,
    hirari_midi_notes_reset_project_state, hirari_midi_notes_reset_project_state_locked,
    hirari_midi_notes_snapshot_take, hirari_midi_notes_snapshot_take_free,
    hirari_midi_notes_unpack, hirari_midi_notes_upsert_checked_with_entry_id, MidiEditGateGuard,
    MidiNoteUpsertResult, ScheduledMidiNoteFfi,
};

fn store(engine: &crate::AudioEngine) -> *mut c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).midi_snapshot_store() as *mut c_void }
}

fn unpack_notes(packed: &[u64]) -> Result<Vec<ScheduledMidiNoteFfi>, ()> {
    let count =
        unsafe { hirari_midi_notes_unpack(packed.as_ptr(), packed.len(), std::ptr::null_mut(), 0) };
    if count == usize::MAX {
        return Err(());
    }
    let mut notes = vec![ScheduledMidiNoteFfi::default(); count];
    if count > 0
        && unsafe {
            hirari_midi_notes_unpack(packed.as_ptr(), packed.len(), notes.as_mut_ptr(), count)
        } != count
    {
        return Err(());
    }
    Ok(notes)
}

impl crate::AudioEngine {
    /// Reset native MIDI state while the caller owns [`MidiEditGateGuard`].
    /// Core keeps its authoring locks and this guard alive across the following
    /// mirror updates, making project replacement atomic to MIDI writers.
    pub(crate) fn reset_midi_project_state_locked(
        &self,
        packed: Vec<u64>,
        gate: &MidiEditGateGuard,
    ) -> bool {
        let Ok(notes) = unpack_notes(&packed) else {
            return false;
        };
        unsafe {
            hirari_midi_notes_reset_project_state_locked(
                store(self),
                notes.as_ptr(),
                notes.len(),
                self.undo_state() as *mut c_void,
                gate,
            )
        }
    }

    /// Replay native undo without reacquiring the MIDI edit gate. Structural
    /// synchronization remains inside the caller's gate interval.
    pub(crate) fn undo_with_midi_gate(&self, gate: &MidiEditGateGuard) -> bool {
        let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(self);
        unsafe {
            crate::undo_edit_host::hirari_undo_edit_undo_locked(
                self.undo_state() as *mut c_void,
                self.log_state() as *const c_void,
                core as *mut c_void,
                gate,
            )
        }
    }

    /// Gate-held native redo counterpart to [`Self::undo_with_midi_gate`].
    pub(crate) fn redo_with_midi_gate(&self, gate: &MidiEditGateGuard) -> bool {
        let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(self);
        unsafe {
            crate::undo_edit_host::hirari_undo_edit_redo_locked(
                self.undo_state() as *mut c_void,
                self.log_state() as *const c_void,
                core as *mut c_void,
                gate,
            )
        }
    }

    /// Abort native transaction callbacks while the caller retains the MIDI
    /// edit gate, allowing Core to restore its baseline before writers resume.
    pub(crate) fn abort_undo_transaction_with_midi_gate(&self, gate: &MidiEditGateGuard) -> bool {
        let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(self);
        unsafe {
            crate::undo_edit_host::hirari_undo_edit_abort_transaction_locked(
                self.undo_state() as *mut c_void,
                core as *mut c_void,
                gate,
            )
        }
    }
}

pub trait MidiNoteEngineExt {
    fn clear_midi_notes(&self);
    fn clear_midi_notes_checked(&self) -> bool;
    fn clear_midi_notes_checked_with_entry_id(&self) -> Result<Option<u64>, ()>;
    fn replace_midi_notes(&self, packed: Vec<u64>, record_undo: bool) -> bool;
    fn replace_midi_notes_with_entry_id(
        &self,
        packed: Vec<u64>,
        record_undo: bool,
    ) -> Result<Option<u64>, ()>;
    fn replace_midi_notes_force_undo(&self, packed: Vec<u64>) -> bool;
    fn replace_midi_notes_force_undo_with_entry_id(
        &self,
        packed: Vec<u64>,
    ) -> Result<Option<u64>, ()>;
    fn reset_midi_project_state(&self, packed: Vec<u64>) -> bool;
    fn midi_notes_snapshot(&self) -> Vec<u64>;
    fn midi_notes_snapshot_checked(&self) -> Option<Vec<u64>>;
    fn remove_midi_notes_range(&self, track_id: u32, start_sample: u64, end_sample: u64) -> bool;
    fn transpose_midi_notes_range(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
        semitones: i32,
    ) -> bool;
    fn move_midi_notes_range(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
        delta_samples: i64,
    ) -> bool;
    fn set_midi_note(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
    );
    fn set_midi_note_checked(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
    ) -> MidiNoteUpsertResult;
    fn set_midi_note_checked_with_entry_id(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
    ) -> (MidiNoteUpsertResult, u64);
}

impl MidiNoteEngineExt for crate::AudioEngine {
    fn clear_midi_notes(&self) {
        let _ = self.clear_midi_notes_checked();
    }

    fn clear_midi_notes_checked(&self) -> bool {
        self.clear_midi_notes_checked_with_entry_id().is_ok()
    }

    fn clear_midi_notes_checked_with_entry_id(&self) -> Result<Option<u64>, ()> {
        self.replace_midi_notes_with_entry_id(Vec::new(), true)
    }

    fn replace_midi_notes(&self, packed: Vec<u64>, record_undo: bool) -> bool {
        self.replace_midi_notes_with_entry_id(packed, record_undo)
            .is_ok()
    }

    fn replace_midi_notes_with_entry_id(
        &self,
        packed: Vec<u64>,
        record_undo: bool,
    ) -> Result<Option<u64>, ()> {
        let notes = unpack_notes(&packed)?;
        let mut entry_id = 0;
        let published = unsafe {
            hirari_midi_notes_replace_with_entry_id(
                store(self),
                notes.as_ptr(),
                notes.len(),
                record_undo,
                self.undo_state() as *mut c_void,
                self.log_state() as *const c_void,
                &mut entry_id,
            )
        };
        if !published {
            return Err(());
        }
        Ok((entry_id != 0).then_some(entry_id))
    }

    fn replace_midi_notes_force_undo(&self, packed: Vec<u64>) -> bool {
        self.replace_midi_notes_force_undo_with_entry_id(packed)
            .is_ok()
    }

    fn replace_midi_notes_force_undo_with_entry_id(
        &self,
        packed: Vec<u64>,
    ) -> Result<Option<u64>, ()> {
        let notes = unpack_notes(&packed)?;
        let mut entry_id = 0;
        let published = unsafe {
            hirari_midi_notes_replace_force_undo_with_entry_id(
                store(self),
                notes.as_ptr(),
                notes.len(),
                self.undo_state() as *mut c_void,
                self.log_state() as *const c_void,
                &mut entry_id,
            )
        };
        if !published {
            return Err(());
        }
        Ok((entry_id != 0).then_some(entry_id))
    }

    fn reset_midi_project_state(&self, packed: Vec<u64>) -> bool {
        let Ok(notes) = unpack_notes(&packed) else {
            return false;
        };
        unsafe {
            hirari_midi_notes_reset_project_state(
                store(self),
                notes.as_ptr(),
                notes.len(),
                self.undo_state() as *mut c_void,
            )
        }
    }

    fn midi_notes_snapshot(&self) -> Vec<u64> {
        self.midi_notes_snapshot_checked().unwrap_or_default()
    }

    fn midi_notes_snapshot_checked(&self) -> Option<Vec<u64>> {
        let store = store(self);
        if store.is_null() {
            return None;
        }
        let mut count = 0usize;
        let notes = unsafe { hirari_midi_notes_snapshot_take(store, &mut count) };
        if notes.is_null() {
            return (count == 0).then(Vec::new);
        }
        let required = unsafe { hirari_midi_notes_pack(notes, count, std::ptr::null_mut(), 0) };
        let packed = if required == usize::MAX {
            None
        } else {
            let mut packed = vec![0; required];
            let written =
                unsafe { hirari_midi_notes_pack(notes, count, packed.as_mut_ptr(), required) };
            (written == required).then_some(packed)
        };
        unsafe { hirari_midi_notes_snapshot_take_free(notes, count) };
        packed
    }

    fn remove_midi_notes_range(&self, track_id: u32, start_sample: u64, end_sample: u64) -> bool {
        self.edit_midi_notes_range(track_id, start_sample, end_sample, 0, 0)
    }

    fn transpose_midi_notes_range(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
        semitones: i32,
    ) -> bool {
        self.edit_midi_notes_range(track_id, start_sample, end_sample, 1, i64::from(semitones))
    }

    fn move_midi_notes_range(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
        delta_samples: i64,
    ) -> bool {
        self.edit_midi_notes_range(track_id, start_sample, end_sample, 2, delta_samples)
    }

    fn set_midi_note(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
    ) {
        let _ = self.set_midi_note_checked(track_id, pitch, velocity, start_sample, length_samples);
    }

    fn set_midi_note_checked(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
    ) -> MidiNoteUpsertResult {
        self.set_midi_note_checked_with_entry_id(
            track_id,
            pitch,
            velocity,
            start_sample,
            length_samples,
        )
        .0
    }

    fn set_midi_note_checked_with_entry_id(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
    ) -> (MidiNoteUpsertResult, u64) {
        let mut entry_id = 0;
        let result = unsafe {
            hirari_midi_notes_upsert_checked_with_entry_id(
                store(self),
                track_id,
                pitch,
                velocity,
                start_sample,
                length_samples,
                self.undo_state() as *mut c_void,
                self.log_state() as *const c_void,
                &mut entry_id,
            )
        };
        (result, entry_id)
    }
}

impl crate::AudioEngine {
    fn edit_midi_notes_range(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
        operation: u32,
        amount: i64,
    ) -> bool {
        unsafe {
            hirari_midi_notes_edit_range(
                store(self),
                track_id,
                start_sample,
                end_sample,
                operation,
                amount,
                self.undo_state() as *mut c_void,
                self.log_state() as *const c_void,
            )
        }
    }
}

fn expression_store(engine: &crate::AudioEngine) -> *mut c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).midi_expression_store() as *mut c_void }
}

impl crate::AudioEngine {
    /// Publishes the playable projection of the project's note-expression
    /// curves for the audio callback's playback blocks.
    pub(crate) fn publish_midi_expressions(&self, events: Vec<PlaybackExpression>) -> bool {
        unsafe {
            hirari_midi_expression_store_publish(
                expression_store(self),
                events.as_ptr(),
                events.len(),
            )
        }
    }
}
