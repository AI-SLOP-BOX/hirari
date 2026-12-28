// Freezes a track's non-destructive MIDI modifiers into its note
// contracts and resets the modifiers (Cubase-style Apply MIDI
// Modifiers). The pitch and velocity math matches live playback:
// transpose is rounded and clamped to 0..=127, velocity is scaled then
// shifted and clamped to 1..=127. The note rewrite is one undo step;
// the modifier reset is a layout edit and is not part of that undo.
// Returns false with no undo when the track is missing, the modifiers
// are neutral or no note changes.
impl HirariCore {
    pub fn apply_track_midi_modifiers(&self, track_id: u32) -> bool {
        let Some((transpose, velocity_shift, velocity_scale, compression, limit)) =
            self.track_midi_modifier_values(track_id)
        else {
            return false;
        };
        if !transpose.is_finite()
            || !velocity_shift.is_finite()
            || !velocity_scale.is_finite()
            || !compression.is_finite()
            || !limit.is_finite()
            || velocity_scale <= 0.0
        {
            return false;
        }
        let transpose = transpose.round() as i32;
        if transpose == 0
            && velocity_shift == 0.0
            && velocity_scale == 1.0
            && compression == 0.0
            && (limit - 127.0).abs() < 1.0e-6
        {
            return false;
        }
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let mut changed = 0usize;
            for note in notes.iter_mut().filter(|note| note.track_id == track_id) {
                let pitch = (i32::from(note.pitch) + transpose).clamp(0, 127) as u8;
                let velocity = crate::track_runtime::modified_note_velocity(
                    note.velocity,
                    velocity_shift,
                    velocity_scale,
                    compression,
                    limit,
                );
                if pitch != note.pitch || velocity != note.velocity {
                    note.pitch = pitch;
                    note.velocity = velocity;
                    changed += 1;
                }
            }
            changed > 0
        });
        if !applied {
            return false;
        }
        let _ = self.reset_track_midi_modifiers(track_id);
        true
    }
}
