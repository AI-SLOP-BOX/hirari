

impl HirariAmeApp {


    /// Ctrl/Cmd+Alt+Shift+J in the MIDI editor: deterministic seeded
    /// timing and velocity humanize scoped to the effective selected
    /// notes only (one keyboard_replace_notes undo entry), leaving
    /// unselected notes untouched and reporting N NOTES HUMANIZED.
    fn humanize_selected_notes_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        const TIMING_STEPS: [f32; 7] = [-1.0, 0.0, 1.0, 0.0, -1.0, 1.0, 0.0];
        const VELOCITY_STEPS: [i32; 7] = [-3, 2, -1, 3, -2, 1, 0];
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for (ordinal, index) in valid.iter().enumerate() {
            let note = &mut notes[*index];
            let start = (note.start_beat + TIMING_STEPS[ordinal % 7] * 0.01).max(0.0);
            let velocity =
                (i32::from(note.velocity) + VELOCITY_STEPS[ordinal % 7]).clamp(1, 127) as u8;
            if (start - note.start_beat).abs() > 1.0e-6 || velocity != note.velocity {
                note.start_beat = start;
                note.velocity = velocity;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set("NO VELOCITY CHANGE".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(format!("{changed} NOTES HUMANIZED"));
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+Y in the MIDI editor: copies the primary
    /// selected note expression curves onto every other selected note on
    /// the same track (Core copy_midi_note_expression, one undo step),
    /// then republishes the roll and reports the copied note count.
    fn copy_note_expression_to_selected_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("NOTE EXPRESSION COPY FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        let existing = self.piano_notes.get();
        let Some(index) = self.selected_note.get() else {
            self.set_transport_feedback("NOTE EXPRESSION NEEDS A SELECTED NOTE".to_owned());
            return false;
        };
        let Some(source) = existing
            .get(index)
            .cloned()
            .filter(|note| note.track_id == track_id)
        else {
            self.set_transport_feedback("NOTE EXPRESSION NEEDS A SELECTED NOTE".to_owned());
            return false;
        };
        let targets: Vec<(u64, u8)> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|selected| *selected != index)
            .filter_map(|selected| existing.get(selected).cloned())
            .filter(|note| note.track_id == track_id)
            .map(|note| {
                (
                    core.beats_to_samples(f64::from(note.start_beat.max(0.0))),
                    note.pitch,
                )
            })
            .collect();
        if targets.is_empty() {
            self.set_transport_feedback("NOTE EXPRESSION NEEDS ANOTHER SELECTED NOTE".to_owned());
            return false;
        }
        let start = core.beats_to_samples(f64::from(source.start_beat.max(0.0)));
        let copied =
            core.copy_midi_note_expression(source.track_id, start, source.pitch, targets, None);
        if copied > 0 {
            republish_notes_from_engine(core, &self.piano_notes);
            self.dirty_piano
                .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
            self.status
                .set(format!("NOTE EXPRESSION COPIED TO {copied} NOTES"));
            true
        } else {
            self.set_transport_feedback("NOTE EXPRESSION COPY FAILED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+O in the MIDI editor: trims same-pitch
    /// overlaps between selected on-track notes so an earlier note ends
    /// at the next note start, inside one keyboard_replace_notes undo
    /// entry, leaving unselected notes untouched.
    fn delete_selected_note_overlaps_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let mut notes = existing.clone();
        let mut groups: std::collections::BTreeMap<u8, Vec<usize>> =
            std::collections::BTreeMap::new();
        for index in &valid {
            groups.entry(notes[*index].pitch).or_default().push(*index);
        }
        let mut trimmed = 0usize;
        for indexes in groups.values_mut() {
            indexes.sort_by(|a, b| {
                notes[*a]
                    .start_beat
                    .total_cmp(&notes[*b].start_beat)
                    .then_with(|| a.cmp(b))
            });
            for pair in indexes.windows(2) {
                let (earlier, later) = (pair[0], pair[1]);
                let earlier_start = notes[earlier].start_beat;
                let next_start = notes[later].start_beat;
                if earlier_start >= next_start - 1.0e-4 {
                    continue;
                }
                let max_length = (next_start - earlier_start).max(0.015625);
                if notes[earlier].length_beats > max_length + 1.0e-4 {
                    notes[earlier].length_beats = max_length;
                    trimmed += 1;
                }
            }
        }
        if trimmed == 0 {
            self.status.set("NO NOTE OVERLAPS".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(format!("{trimmed} NOTE OVERLAPS REMOVED"));
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+V in the MIDI editor: ramps the selected
    /// on-track note velocities linearly from 40 to 120 in start-beat
    /// order through one keyboard_replace_notes undo entry.
    fn ramp_selected_note_velocity_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let mut order = valid;
        order.sort_by(|a, b| {
            existing[*a]
                .start_beat
                .total_cmp(&existing[*b].start_beat)
                .then_with(|| existing[*a].pitch.cmp(&existing[*b].pitch))
                .then_with(|| a.cmp(b))
        });
        let count = order.len();
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for (position, index) in order.into_iter().enumerate() {
            let target = if count <= 1 {
                80.0_f32
            } else {
                40.0 + 80.0 * (position as f32) / ((count - 1) as f32)
            };
            let next = target.round().clamp(1.0, 127.0) as u8;
            if notes[index].velocity != next {
                notes[index].velocity = next;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set("VELOCITY ALREADY RAMPED".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(if count == 1 {
                "NOTE VELOCITY 80".to_owned()
            } else {
                format!("{count} NOTES VELOCITY RAMPED 40→120")
            });
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+F in the MIDI editor: sets every selected
    /// on-track note length to the current snap step through one
    /// keyboard_replace_notes undo entry.
    fn set_selected_note_fixed_length_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let length = self.clipboard_snap_step().max(0.015625);
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for index in valid {
            if (notes[index].length_beats - length).abs() > 1.0e-4 {
                notes[index].length_beats = length;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set("NOTE LENGTHS ALREADY SET".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(if changed == 1 {
                format!("NOTE LENGTH {length:.2} BEATS")
            } else {
                format!("{changed} NOTES LENGTH SET TO {length:.2} BEATS")
            });
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+] / [ in the MIDI editor: doubles or halves
    /// the length of every selected on-track note through one
    /// keyboard_replace_notes undo entry, clamped to 0.015625..64 beats.
    fn scale_selected_note_lengths_keyboard(&self, factor: f32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let mut notes = existing.clone();
        let mut changed = 0usize;
        let mut last_length = 0.0_f32;
        for index in valid {
            let next = (notes[index].length_beats * factor).clamp(0.015625, 64.0);
            if (next - notes[index].length_beats).abs() > 1.0e-4 {
                notes[index].length_beats = next;
                changed += 1;
                last_length = next;
            }
        }
        if changed == 0 {
            self.status.set("NOTE LENGTHS UNCHANGED".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(if changed == 1 {
                format!("NOTE LENGTH {last_length:.2} BEATS")
            } else if factor > 1.0 {
                format!("{changed} NOTES LENGTHS DOUBLED")
            } else {
                format!("{changed} NOTES LENGTHS HALVED")
            });
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+S in the MIDI editor: snaps every selected
    /// on-track note to the nearest pitch in the project tonal scale
    /// through one keyboard_replace_notes undo entry, mirroring the
    /// SNAP TO SCALE toolbar button.
    fn snap_selected_notes_to_scale_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("SCALE SNAP FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for index in valid {
            let snapped = core
                .nearest_tonal_scale_pitch(i32::from(notes[index].pitch))
                .clamp(0, 127) as u8;
            if snapped != notes[index].pitch {
                notes[index].pitch = snapped;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set("SCALE SNAP: ALL IN SCALE".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(format!("SCALE SNAP: {changed} NOTES"));
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+PageUp/PageDown in the MIDI editor: expands or
    /// compresses every selected on-track note velocity around 100 (expand
    /// x1.25, compress x0.75, clamped 1..127) through one undo entry.
    fn compress_expand_selected_note_velocities_keyboard(&self, expand: bool) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let mut notes = existing.clone();
        let mut changed = 0usize;
        let mut last_velocity = 0u8;
        for index in valid {
            let current = f32::from(notes[index].velocity);
            let factor = if expand { 1.25 } else { 0.75 };
            let next = (100.0 + (current - 100.0) * factor)
                .round()
                .clamp(1.0, 127.0) as u8;
            if next != notes[index].velocity {
                notes[index].velocity = next;
                changed += 1;
                last_velocity = next;
            }
        }
        if changed == 0 {
            self.status.set("VELOCITIES UNCHANGED".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(if changed == 1 {
                format!("NOTE VELOCITY {last_velocity}")
            } else if expand {
                format!("{changed} NOTES VELOCITY EXPANDED")
            } else {
                format!("{changed} NOTES VELOCITY COMPRESSED")
            });
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+0 in the MIDI editor and Edit menu: sets every
    /// selected on-track note's velocity to the default 100 in one
    /// keyboard_replace_notes undo step.
    fn reset_selected_note_velocities_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for index in valid {
            if notes[index].velocity != 100 {
                notes[index].velocity = 100;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set("VELOCITIES ALREADY 100".to_owned());
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(if changed == 1 {
                "NOTE VELOCITY 100".to_owned()
            } else {
                format!("{changed} NOTES VELOCITIES SET TO 100")
            });
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+B in the MIDI editor: toggles the ghost-notes
    /// display (other tracks faint behind the edited track), bumps the
    /// piano repaint and reports GHOST NOTES ON/OFF.
    fn toggle_ghost_notes_keyboard(&self) -> bool {
        let on = crate::ameui::shell::draw_piano::toggle_ghost_notes();
        self.status.set(if on {
            "GHOST NOTES ON".to_owned()
        } else {
            "GHOST NOTES OFF".to_owned()
        });
        self.dirty_piano.set((
            self.piano_track.get(),
            self.dirty_piano.get().1.wrapping_add(1),
        ));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        true
    }

    /// Ctrl/Cmd+Alt+Shift+D in the MIDI editor: toggles DRUM mode on the
    /// piano roll and reports DRUM MODE ON/OFF while bumping the repaint.
    fn toggle_drum_mode_keyboard(&self) -> bool {
        let next = !self.drum_mode.get();
        self.drum_mode.set(next);
        self.dirty_drum_mode.set(true);
        self.status.set(if next {
            "DRUM MODE ON".to_owned()
        } else {
            "DRUM MODE OFF".to_owned()
        });
        self.dirty_piano.set((
            self.piano_track.get(),
            self.dirty_piano.get().1.wrapping_add(1),
        ));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        true
    }

    /// Ctrl/Cmd+Alt+Shift+I in the MIDI editor: toggles input quantize on
    /// MIDI recording takes and reports INPUT QUANTIZE ON/OFF.
    fn toggle_input_quantize_midi_keyboard(&self) -> bool {
        let next = !self.input_quantize_midi.get();
        self.input_quantize_midi.set(next);
        self.status.set(if next {
            "INPUT QUANTIZE ON".to_owned()
        } else {
            "INPUT QUANTIZE OFF".to_owned()
        });
        true
    }

    /// Ctrl/Cmd+Alt+Shift+U in the MIDI editor: cycles the selected
    /// groove template through NONE and every extracted template,
    /// reporting GROOVE <name> or GROOVE NONE.
    fn cycle_groove_template_keyboard(&self) -> bool {
        let templates = self.groove_templates.get();
        let ids: Vec<u32> = templates.iter().map(|groove| groove.id).collect();
        let next = match ids.iter().position(|id| *id == self.groove_selected.get()) {
            Some(index) if index + 1 < ids.len() => ids[index + 1],
            Some(_) => 0,
            None => ids.first().copied().unwrap_or(0),
        };
        self.groove_selected.set(next);
        let name = templates
            .iter()
            .find(|groove| groove.id == next)
            .map(|groove| groove.name.clone())
            .unwrap_or_else(|| "NONE".to_owned());
        self.status.set(format!("GROOVE {name}"));
        true
    }

    /// Ctrl/Cmd+Alt+Shift+Backspace in the MIDI editor: deletes the
    /// selected groove template through Core, clears the selection when
    /// it named the deleted template and refreshes the groove mirror.
    fn delete_selected_groove_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Delete groove FAILED".to_owned());
            return false;
        };
        let groove_id = self.groove_selected.get();
        if groove_id == 0 {
            self.set_transport_feedback("No groove selected".to_owned());
            return false;
        }
        let name = self
            .groove_templates
            .get()
            .iter()
            .find(|groove| groove.id == groove_id)
            .map(|groove| groove.name.clone())
            .unwrap_or_else(|| groove_id.to_string());
        if engine_checked(core.delete_groove(groove_id), "Delete groove", |msg| {
            self.set_transport_feedback(msg)
        }) {
            if self.groove_selected.get() == groove_id {
                self.groove_selected.set(0);
            }
            if let Some(templates) =
                crate::ui_shared::arrange_model::try_parse_grooves(&core.grooves_json())
            {
                self.groove_templates.set(templates);
            }
            self.status.set(format!("GROOVE DELETED: {name}"));
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+M in the MIDI editor: moves every selected
    /// on-track note as one group so the earliest selected start lands
    /// on the snapped playhead, preserving relative offsets inside one
    /// keyboard_replace_notes undo entry.
    fn move_selected_notes_to_playhead_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let min_start = valid
            .iter()
            .map(|index| existing[*index].start_beat)
            .fold(f32::INFINITY, f32::min);
        if !min_start.is_finite() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let origin = self.clipboard_snapped_playhead() as f32;
        let delta = origin - min_start;
        if delta.abs() < 1.0e-5 {
            self.status.set(if valid.len() == 1 {
                "NOTE ALREADY AT PLAYHEAD".to_owned()
            } else {
                format!("{} NOTES ALREADY AT PLAYHEAD", valid.len())
            });
            return true;
        }
        let mut notes = existing.clone();
        for index in &valid {
            notes[*index].start_beat = (notes[*index].start_beat + delta).max(0.0);
        }
        let expected: Vec<(usize, PianoNote)> = valid
            .iter()
            .map(|index| (*index, notes[*index].clone()))
            .collect();
        let primary_before = self.selected_note.get();
        let extras_before = self.selected_notes.get();
        if self.keyboard_replace_notes(notes) {
            let republished = self.piano_notes.get();
            let mut claimed = vec![false; republished.len()];
            let mut mapping: Vec<(usize, Option<usize>)> = Vec::new();
            for (old_index, want) in &expected {
                let hit = republished.iter().enumerate().find(|(index, note)| {
                    !claimed[*index]
                        && note.track_id == want.track_id
                        && note.pitch == want.pitch
                        && note.velocity == want.velocity
                        && note.articulation == want.articulation
                        && (note.start_beat - want.start_beat).abs() < 0.01
                        && (note.length_beats - want.length_beats).abs() < 0.01
                });
                let new_index = if let Some((index, _)) = hit {
                    claimed[index] = true;
                    Some(index)
                } else {
                    None
                };
                mapping.push((*old_index, new_index));
            }
            let relocate = |old: usize| {
                mapping
                    .iter()
                    .find(|(index, _)| *index == old)
                    .and_then(|(_, new)| *new)
            };
            self.selected_note
                .set(primary_before.and_then(relocate).or(primary_before));
            let mut extras: Vec<usize> = extras_before
                .iter()
                .filter_map(|old| relocate(*old))
                .collect();
            extras.sort_unstable();
            extras.dedup();
            self.selected_notes.set(extras);
            self.status.set(if valid.len() == 1 {
                format!("NOTE MOVED TO PLAYHEAD @ {origin:.2} BEATS")
            } else {
                format!(
                    "{} NOTES MOVED TO PLAYHEAD @ {origin:.2} BEATS",
                    valid.len()
                )
            });
            true
        } else {
            false
        }
    }
}
