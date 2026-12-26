

impl HirariAmeApp {


    /// Arrange menu: trims every selected unlocked audio clip that extends
    /// outside the cycle range to the cycle boundaries (clips fully inside
    /// stay untouched, clips outside are skipped) in one undo step.
    fn trim_selected_clips_to_cycle_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let cycle_start = f64::from(self.cycle_start_beats.get());
        let cycle_end = f64::from(self.cycle_end_beats.get());
        if !cycle_start.is_finite() || !cycle_end.is_finite() || cycle_end <= cycle_start + 1.0e-4 {
            self.set_transport_feedback("No cycle range".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32, f32, f32)> = Vec::new();
        let mut skipped = 0usize;
        let mut inside = 0usize;
        let mut outside = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.midi || clip.id <= 0 || clip.locked {
                skipped += 1;
                continue;
            }
            let start = f64::from(clip.start_beat);
            let length = f64::from(clip.length_beats.max(0.0));
            if length <= 1.0e-4 {
                outside += 1;
                continue;
            }
            let end = start + length;
            let overlap_start = start.max(cycle_start);
            let overlap_end = end.min(cycle_end);
            if overlap_end <= overlap_start + 1.0e-4 {
                outside += 1;
                continue;
            }
            if overlap_start <= start + 1.0e-4 && overlap_end >= end - 1.0e-4 {
                inside += 1;
                continue;
            }
            let span = clip.trim_end - clip.trim_start;
            let fraction_start = ((overlap_start - start) / length).clamp(0.0, 1.0) as f32;
            let fraction_end = ((overlap_end - start) / length).clamp(0.0, 1.0) as f32;
            let new_start = clip.trim_start + span * fraction_start;
            let new_end = clip.trim_start + span * fraction_end;
            if new_end - new_start < 1.0e-4 {
                outside += 1;
                continue;
            }
            plans.push((*track_id, clip.id as u32, new_start, new_end));
        }
        if plans.is_empty() {
            if inside > 0 {
                self.status.set("CLIPS ALREADY WITHIN CYCLE".to_owned());
            } else if outside > 0 {
                self.set_transport_feedback("Selected clips do not overlap the cycle".to_owned());
            } else if skipped > 0 {
                self.set_transport_feedback("Clip trim supports audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Trim Clips to Cycle");
        for (track_id, clip_id, new_start, new_end) in &plans {
            if !core.set_region_trim(*track_id, *clip_id, *new_start, *new_end) {
                abort_undo_checked(core, "Trim clips to cycle", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP TRIM REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Trim clips to cycle", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            let mut message = if plans.len() == 1 && effective.len() == 1 {
                "CLIP TRIMMED TO CYCLE".to_owned()
            } else {
                format!("{} CLIPS TRIMMED TO CYCLE", plans.len())
            };
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SKIPPED"));
            }
            self.status.set(message);
            true
        } else {
            false
        }
    }

    /// Alt+Shift+[ / ] in ARRANGE and Arrange menu: trims the start or
    /// end edge of every selected unlocked audio clip to the playhead
    /// position inside its current source window, in one undo step.
    fn trim_selected_clips_at_playhead_keyboard(&self, trim_start: bool) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let playhead = f64::from(self.playhead_beats.get());
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32, f32, f32)> = Vec::new();
        let mut skipped = 0usize;
        let mut outside = 0usize;
        let mut unchanged = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.midi || clip.id <= 0 || clip.locked {
                skipped += 1;
                continue;
            }
            let start = f64::from(clip.start_beat);
            let length = f64::from(clip.length_beats.max(0.0));
            if length <= 1.0e-4 || playhead < start - 1.0e-4 || playhead > start + length + 1.0e-4 {
                outside += 1;
                continue;
            }
            let fraction = ((playhead - start) / length).clamp(0.0, 1.0) as f32;
            let span = clip.trim_end - clip.trim_start;
            let (new_start, new_end) = if trim_start {
                (clip.trim_start + span * fraction, clip.trim_end)
            } else {
                (clip.trim_start, clip.trim_start + span * fraction)
            };
            if new_end - new_start < 1.0e-4
                || ((new_start - clip.trim_start).abs() < 1.0e-4
                    && (new_end - clip.trim_end).abs() < 1.0e-4)
            {
                unchanged += 1;
                continue;
            }
            plans.push((*track_id, clip.id as u32, new_start, new_end));
        }
        let edge = if trim_start { "START" } else { "END" };
        if plans.is_empty() {
            if unchanged > 0 {
                self.status.set(if unchanged == 1 && effective.len() == 1 {
                    format!("CLIP {edge} ALREADY AT PLAYHEAD")
                } else {
                    format!("{unchanged} CLIPS {edge} ALREADY AT PLAYHEAD")
                });
            } else if outside > 0 {
                self.set_transport_feedback("Playhead is outside selected clips".to_owned());
            } else if skipped > 0 {
                self.set_transport_feedback("Clip trim supports audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction(if trim_start {
            "Trim Clip Start to Playhead"
        } else {
            "Trim Clip End to Playhead"
        });
        for (track_id, clip_id, new_start, new_end) in &plans {
            if !core.set_region_trim(*track_id, *clip_id, *new_start, *new_end) {
                abort_undo_checked(core, "Trim clip at playhead", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP TRIM REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Trim clip at playhead", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            let mut message = if plans.len() == 1 && effective.len() == 1 {
                format!("CLIP {edge} TRIMMED TO PLAYHEAD")
            } else {
                format!("{} CLIPS {edge} TRIMMED TO PLAYHEAD", plans.len())
            };
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SKIPPED"));
            }
            self.status.set(message);
            true
        } else {
            false
        }
    }

    /// Arrange menu / context clip trim: resets the trim window to the
    /// full source (0..1) for an audio clip as one undo transaction.
    fn reset_selected_clip_trim_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32)> = Vec::new();
        let mut skipped = 0usize;
        let mut full = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.midi || clip.id <= 0 || clip.locked {
                skipped += 1;
                continue;
            }
            if clip.trim_start.abs() < 1.0e-5 && (clip.trim_end - 1.0).abs() < 1.0e-5 {
                full += 1;
                continue;
            }
            plans.push((*track_id, clip.id as u32));
        }
        if plans.is_empty() {
            if full > 0 {
                self.status.set(if full == 1 {
                    "CLIP TRIM FULL".to_owned()
                } else {
                    format!("{full} CLIPS TRIM FULL")
                });
            } else if skipped > 0 {
                self.set_transport_feedback("Clip trim supports audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Reset Clip Trim");
        for (track_id, clip_id) in &plans {
            if !core.set_region_trim(*track_id, *clip_id, 0.0, 1.0) {
                let _ = core.abort_undo_transaction();
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP TRIM RESET REJECTED".to_owned());
                return false;
            }
        }
        let _ = core.end_undo_transaction();
        self.refresh_arrange_state(core);
        let mut message = if plans.len() == 1 && effective.len() == 1 {
            "CLIP TRIM RESET".to_owned()
        } else {
            format!("{} CLIPS TRIM RESET", plans.len())
        };
        if skipped > 0 {
            message.push_str(&format!(" · {skipped} SKIPPED"));
        }
        self.status.set(message);
        true
    }

    /// Arrange menu / context clip fade shape: advances one fade edge
    /// through Linear -> S-Curve -> Exponential -> Equal Power as one
    /// undo transaction (audio clips only), leaving the other edge
    /// untouched.
    fn cycle_selected_clip_fade_shape_action(&self, fade_in: bool) -> bool {
        use crate::ameui::cards::clip_inspector::{fade_shape_name, next_fade_shape};
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32, u8, u8, u8)> = Vec::new();
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.midi || clip.id <= 0 || clip.locked {
                continue;
            }
            let current = if fade_in {
                clip.fade_in_shape
            } else {
                clip.fade_out_shape
            };
            let next = next_fade_shape(current);
            let (new_in, new_out) = if fade_in {
                (next, clip.fade_out_shape)
            } else {
                (clip.fade_in_shape, next)
            };
            plans.push((*track_id, clip.id as u32, new_in, new_out, next));
        }
        if plans.is_empty() {
            self.set_transport_feedback("Clip fades support audio clips".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Cycle Clip Fade Shape");
        for (track_id, clip_id, new_in, new_out, _) in &plans {
            if !core.set_region_fade_shapes(*track_id, *clip_id, *new_in, *new_out) {
                abort_undo_checked(core, "Cycle fade shape", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP FADE SHAPE CHANGE REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Cycle fade shape", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            let edge = if fade_in { "IN" } else { "OUT" };
            self.status.set(if plans.len() == 1 {
                format!("FADE {edge} SHAPE {}", fade_shape_name(plans[0].4))
            } else {
                format!("{} CLIPS FADE {edge} SHAPE CYCLED", plans.len())
            });
            true
        } else {
            false
        }
    }

    /// Ctrl+Shift+Left/Right in the MIDI editor: nudges every selected
    /// note on the current track by one snap step (clamped at beat 0),
    /// one undo entry; the selection is relocated to the republished
    /// note indexes after the replace.
    /// J in the piano roll: the LEGATO tool's keyboard path — extends
    /// each selected note to the next same-pitch note on the track in
    /// one engine undo entry, then republishes the note mirror.
    fn legato_selected_notes_keyboard(&self) {
        if self.arrange_locked.get() {
            let _ = engine_checked(false, "Legato", |msg| self.set_transport_feedback(msg));
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            return;
        }
        let indexes = self.keyboard_effective_selected_notes();
        if indexes.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        if engine_checked(
            core.legato_selected_notes(track_id, &indexes),
            "Legato",
            |msg| self.set_transport_feedback(msg),
        ) {
            republish_notes_from_engine(&core, &self.piano_notes);
            self.status.set("LEGATO APPLIED".to_owned());
            self.dirty_piano
                .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
        }
    }

    /// Ctrl/Cmd+E in the piano roll: splits the selected notes at the
    /// playhead (the SPLIT toolbar button's keyboard path), keeping
    /// unaffected selections relocated by value across the republish.
    fn split_selected_notes_keyboard(&self) {
        if self.arrange_locked.get() {
            let _ = engine_checked(false, "Split note", |msg| self.set_transport_feedback(msg));
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            return;
        }
        let indexes = self.keyboard_effective_selected_notes();
        if indexes.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let split_beat = self.playhead_beats.get() as f32;
        let notes = self.piano_notes.get();
        let skipped_note = crate::ameui::shell::draw_piano::selected_other_track_indexes(
            &notes, track_id, &indexes,
        )
        .len();
        let Some(outcome) = crate::ameui::shell::draw_piano::split_notes_at_beat_detailed(
            &notes, track_id, &indexes, split_beat,
        ) else {
            let has_current_selected = indexes.iter().any(|index| {
                notes
                    .get(*index)
                    .is_some_and(|note| note.track_id == track_id)
            });
            let message = if skipped_note == 0 {
                "Playhead not inside selected note".to_owned()
            } else if has_current_selected {
                format!(
                    "Playhead not inside selected note; \
                     {skipped_note} selected on other tracks skipped"
                )
            } else {
                format!(
                    "No selected note on this track; \
                     {skipped_note} selected on other tracks skipped"
                )
            };
            self.set_transport_feedback(message);
            return;
        };
        let split_count = outcome.split_indexes.len();
        let primary_before = self.selected_note.get();
        let retained_indexes: Vec<usize> = indexes
            .iter()
            .copied()
            .filter(|index| *index < notes.len() && !outcome.split_indexes.contains(index))
            .collect();
        let retained_expected: Vec<PianoNote> = retained_indexes
            .iter()
            .map(|index| notes[*index].clone())
            .collect();
        let feedback_before = self.transport_feedback.get();
        let applied = replace_notes(
            &core,
            &self.piano_notes,
            outcome.notes,
            Some(&self.transport_feedback),
        );
        let undo_commit_failed = !applied
            && self.transport_feedback.get() != feedback_before
            && self
                .transport_feedback
                .get()
                .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
        if !applied && !undo_commit_failed {
            if self.transport_feedback.get() == feedback_before {
                let message = if skipped_note == 0 {
                    "Split note FAILED".to_owned()
                } else {
                    format!(
                        "Split note FAILED; \
                         {skipped_note} selected on other tracks skipped"
                    )
                };
                self.set_transport_feedback(message);
            }
            return;
        }
        let republished = self.piano_notes.get();
        let located =
            crate::ameui::shell::draw_piano::locate_notes_by_value_excluding_split_produced(
                &republished,
                &retained_expected,
                &outcome.split_produced_notes,
            );
        let new_primary = primary_before.and_then(|primary| {
            retained_indexes
                .iter()
                .position(|index| *index == primary)
                .and_then(|position| located[position])
        });
        let retained_new: Vec<usize> = located
            .into_iter()
            .flatten()
            .filter(|index| Some(*index) != new_primary)
            .collect();
        self.selected_note.set(new_primary);
        self.selected_notes.set(retained_new);
        self.dirty_piano
            .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        if applied {
            if skipped_note == 0 {
                self.status.set(format!(
                    "NOTE SPLIT AT {split_beat:.2} BEATS: {split_count} NOTES"
                ));
            } else {
                self.status.set(format!(
                    "NOTE SPLIT AT {split_beat:.2} BEATS: {split_count} NOTES; \
                     {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
                ));
            }
        }
    }

    /// Ctrl/Cmd+Shift+Q in the MIDI editor: snaps every selected note
    /// end on the current track to the current snap grid (start beats
    /// unchanged), one undo entry; selection is relocated by value
    /// across the republish.
    fn quantize_selected_note_ends_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let step = self.clipboard_snap_step();
        let floor = crate::ameui::shell::draw_piano::PIANO_SPLIT_MIN_BEATS;
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for index in &valid {
            let start = notes[*index].start_beat;
            let end = start + notes[*index].length_beats;
            let snapped_end =
                crate::ui_shared::arrange_model::snap_beats(end, step).max(start + floor);
            let new_length = (snapped_end - start).max(floor);
            if (new_length - notes[*index].length_beats).abs() > 0.0001 {
                notes[*index].length_beats = new_length;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set("NOTE ENDS ALREADY QUANTIZED".to_owned());
            return;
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
            self.status.set(if changed == 1 {
                "NOTE END QUANTIZED".to_owned()
            } else {
                format!("{changed} NOTE ENDS QUANTIZED")
            });
        }
    }

    fn nudge_selected_notes_keyboard(&self, direction: f32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len() && existing[*index].track_id == track_id)
            .collect();
        if valid.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let step = self.clipboard_snap_step() * direction;
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for index in &valid {
            let before = notes[*index].start_beat;
            let after = (before + step).max(0.0);
            if (after - before).abs() > 0.0001 {
                notes[*index].start_beat = after;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set(
                if direction < 0.0 {
                    "NOTE AT START"
                } else {
                    "NOTE NUDGE"
                }
                .to_owned(),
            );
            return;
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
            self.status.set(if changed == 1 {
                format!("NOTE NUDGED {:+.2} BEATS", step)
            } else {
                format!("{changed} NOTES NUDGED {:+.2} BEATS", step)
            });
        }
    }
}
