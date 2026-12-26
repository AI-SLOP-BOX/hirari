

impl HirariAmeApp {


    /// Shift+Q in the MIDI editor: snaps the primary selected note's
    /// start to the current snap grid, one undo entry.
    fn quantize_selected_note_keyboard(&self) {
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
        let mut notes = existing.clone();
        let mut changed = 0usize;
        for index in &valid {
            let before = notes[*index].start_beat;
            let after = crate::ui_shared::arrange_model::snap_beats(before, step).max(0.0);
            if (after - before).abs() > 0.0001 {
                notes[*index].start_beat = after;
                changed += 1;
            }
        }
        if changed == 0 {
            self.status.set("NOTE ALREADY QUANTIZED".to_owned());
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
                "NOTE QUANTIZED".to_owned()
            } else {
                format!("{changed} NOTES QUANTIZED")
            });
        }
    }

    /// Shift+C cycles the selected track through the track color
    /// palette (skipping to the next entry from its current custom
    /// color, or starting at the first color when none is set).
    fn cycle_selected_track_color_action(&self) -> bool {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return false;
        }
        let Some(track) = self
            .tracks
            .get()
            .into_iter()
            .find(|track| track.id == selected)
        else {
            self.status.set("No track selected".to_owned());
            return false;
        };
        let palette = crate::ui_shared::arrange_model::TRACK_COLOR_PALETTE;
        let next_index = track
            .visual_color
            .and_then(|rgb| {
                palette.iter().position(|(_, color)| {
                    crate::ui_shared::arrange_model::packed_track_color(*color) == rgb
                })
            })
            .map(|index| index + 1)
            .unwrap_or(0)
            % palette.len();
        let (_, color) = palette[next_index];
        self.set_ctx_track_color(selected, color);
        true
    }

    /// Toggles one clip's mute flag through Core set_region_muted,
    /// refreshes the arrangement mirror and reports MUTED/UNMUTED.
    fn toggle_ctx_clip_mute(&self, track_id: u32, clip_id: i32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(clip) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| clip.muted)
        }) else {
            self.set_transport_feedback("No clip selected".to_owned());
            return;
        };
        let Some(core) = &self.core else { return };
        let next = !clip;
        if core.set_region_muted(track_id, clip_id as u32, next) {
            self.refresh_arrange_state(core);
            self.status
                .set(if next { "CLIP MUTED" } else { "CLIP UNMUTED" }.to_owned());
        } else {
            self.set_transport_feedback("Could not mute clip".to_owned());
        }
    }

    /// Mute toggle for the primary selected clip (Ctrl+Shift+M /
    /// Arrange menu), sharing toggle_ctx_clip_mute.
    fn toggle_selected_clip_mute_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        if effective.len() == 1 {
            let (track_id, clip_id) = effective[0];
            self.toggle_ctx_clip_mute(track_id, clip_id);
            return true;
        }
        let states: Vec<(u32, i32, bool, bool)> = self.tracks.with(|tracks| {
            effective
                .iter()
                .filter_map(|(track_id, clip_id)| {
                    tracks
                        .iter()
                        .find(|track| track.id == *track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                        .map(|clip| (*track_id, *clip_id, clip.muted, clip.locked))
                })
                .collect()
        });
        if states.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let target = !states.iter().all(|state| state.2);
        let Some(core) = &self.core else { return false };
        let mut changed = 0usize;
        for (track_id, clip_id, _, locked) in &states {
            if *locked {
                continue;
            }
            if core.set_region_muted(*track_id, *clip_id as u32, target) {
                changed += 1;
            }
        }
        if changed == 0 {
            self.set_transport_feedback(
                if target {
                    "Could not mute selected clips"
                } else {
                    "Could not unmute selected clips"
                }
                .to_owned(),
            );
            return false;
        }
        self.refresh_arrange_state(core);
        self.status.set(if target {
            format!("{changed} CLIPS MUTED")
        } else {
            format!("{changed} CLIPS UNMUTED")
        });
        true
    }

    /// Ctrl+Up/Down in the MIDI editor: raises/lowers the primary
    /// selected note velocity by 1 (1..=127), one undo entry through
    /// keyboard_replace_notes, with a status readout.
    fn adjust_selected_note_velocity_keyboard(&self, delta: i32) {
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
        let mut notes = existing.clone();
        let mut changed = 0usize;
        let mut last_next = 0i32;
        for index in valid {
            let before = i32::from(notes[index].velocity);
            let next = (before + delta).clamp(1, 127);
            if next != before {
                notes[index].velocity = next as u8;
                changed += 1;
                last_next = next;
            }
        }
        if changed == 0 {
            self.status.set(
                if delta > 0 {
                    "VELOCITY AT MAXIMUM"
                } else {
                    "VELOCITY AT MINIMUM"
                }
                .to_owned(),
            );
            return;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(if changed == 1 {
                format!("NOTE VELOCITY {last_next}")
            } else {
                format!("{changed} NOTES VELOCITY {delta:+}")
            });
        }
    }

    /// Ctrl/Cmd+Alt+Shift+Up/Down in the MIDI editor: scales every
    /// selected on-track note velocity by 1.10 or 0.90 (rounded and
    /// clamped to 1..=127) through one keyboard_replace_notes undo entry,
    /// reporting NOTE VELOCITY for a single note or the scaled count.
    fn scale_selected_note_velocity_keyboard(&self, factor: f32) -> bool {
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
        let mut last_next = 0i32;
        for index in valid {
            let before = i32::from(notes[index].velocity);
            let next = ((before as f32) * factor).round() as i32;
            let next = next.clamp(1, 127);
            if next != before {
                notes[index].velocity = next as u8;
                changed += 1;
                last_next = next;
            }
        }
        if changed == 0 {
            self.status.set(
                if factor > 1.0 {
                    "VELOCITY AT MAXIMUM"
                } else {
                    "VELOCITY AT MINIMUM"
                }
                .to_owned(),
            );
            return true;
        }
        if self.keyboard_replace_notes(notes) {
            self.status.set(if changed == 1 {
                format!("NOTE VELOCITY {last_next}")
            } else {
                format!("{changed} NOTES VELOCITY SCALED ×{factor:.2}")
            });
            true
        } else {
            false
        }
    }

    /// Runs one audio-clip process operation on the primary selected
    /// unlocked audio clip through the same Core calls as the AUDIO EDIT
    /// card buttons (normalize, remove DC, silence, fixed gain, split at
    /// silence), refreshing the arrange mirror and reporting the result.
    fn selected_audio_clip_process_action(&self, action: &str) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some((track_id, clip_id)) = self.selected_clip.get() else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        if clip_id <= 0 {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Clip process FAILED".to_owned());
            return false;
        };
        let eligible = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .is_some_and(|clip| !clip.midi && !clip.locked)
        });
        if !eligible {
            self.set_transport_feedback("Select an unlocked audio clip".to_owned());
            return false;
        }
        if action == "split_silence" {
            let rate = self.sample_rate.get().round() as usize;
            let min_length = (rate / 20).max(1);
            let applied =
                core.split_region_at_silence_auto(track_id, clip_id as u32, 0.02, min_length);
            self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
            if applied > 0 {
                self.status
                    .set(format!("CLIP SPLIT AT SILENCE · {applied} CUTS"));
                return true;
            }
            self.set_transport_feedback("No silence found in clip".to_owned());
            return false;
        }
        let (ok, failure, success) = match action {
            "normalize" => (
                core.normalize_region_peak(track_id, clip_id as u32),
                "Normalize peak",
                "CLIP NORMALIZED",
            ),
            "normalize_minus1" => (
                core.normalize_region_peak_to(track_id, clip_id as u32, -1.0),
                "Normalize to -1 dBFS",
                "CLIP NORMALIZED TO -1 dBFS",
            ),
            "remove_dc" => (
                core.remove_region_dc(track_id, clip_id as u32),
                "Remove DC",
                "CLIP DC REMOVED",
            ),
            "silence" => (
                core.silence_region(track_id, clip_id as u32),
                "Silence clip",
                "CLIP SILENCED",
            ),
            "gain_up" => (
                core.apply_region_gain_db(track_id, clip_id as u32, 3.0),
                "Gain +3 dB",
                "CLIP GAIN +3 dB",
            ),
            "gain_down" => (
                core.apply_region_gain_db(track_id, clip_id as u32, -3.0),
                "Gain -3 dB",
                "CLIP GAIN -3 dB",
            ),
            _ => return false,
        };
        let applied = engine_checked(ok, failure, |msg| self.set_transport_feedback(msg));
        self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
        if applied {
            self.status.set(success.to_owned());
        }
        applied
    }

    /// Runs one arranger section command over the current cycle range,
    /// mirroring the ARRANGE toolbar SECTION select (move right, repeat
    /// x2, delete, bake, bake and remove sources) through the same Core
    /// section primitives and reporting the outcome.
    fn arranger_section_action(&self, command: &str) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Section edit FAILED".to_owned());
            return false;
        };
        let start = f64::from(self.cycle_start_beats.get());
        let end = f64::from(self.cycle_end_beats.get());
        let message = if command == "bake" || command == "replace" {
            let written = if command == "replace" {
                core.arranger_flatten_in_place()
            } else {
                core.arranger_flatten()
            };
            if written == 0 {
                self.set_transport_feedback("Could not bake the named sections".to_owned());
                return false;
            }
            format!("BAKED {written} SECTIONS")
        } else if !(start.is_finite() && end.is_finite()) || end <= start {
            self.set_transport_feedback("Set a cycle range before editing a section".to_owned());
            return false;
        } else {
            match command {
                "move" => {
                    if !core.arranger_section_move(start, end, end - start) {
                        self.set_transport_feedback(
                            "Could not edit this section; check crossing or locked regions"
                                .to_owned(),
                        );
                        return false;
                    }
                    let new_end = end + (end - start);
                    if core.set_cycle_range(
                        core.beats_to_samples(end),
                        core.beats_to_samples(new_end),
                        self.loop_enabled.get(),
                    ) {
                        self.cycle_start_beats.set(end as f32);
                        self.cycle_end_beats.set(new_end as f32);
                    }
                    "SECTION MOVED RIGHT".to_owned()
                }
                "repeat" => {
                    if core.arranger_section_repeat(start, end, 2) == 0 {
                        self.set_transport_feedback(
                            "Could not edit this section; check crossing or locked regions"
                                .to_owned(),
                        );
                        return false;
                    }
                    "SECTION REPEATED".to_owned()
                }
                "move_left" => {
                    if !core.arranger_section_move(start, end, -(end - start)) {
                        self.set_transport_feedback(
                            "Could not edit this section; check crossing or locked regions"
                                .to_owned(),
                        );
                        return false;
                    }
                    let new_start = start - (end - start);
                    if core.set_cycle_range(
                        core.beats_to_samples(new_start),
                        core.beats_to_samples(start),
                        self.loop_enabled.get(),
                    ) {
                        self.cycle_start_beats.set(new_start as f32);
                        self.cycle_end_beats.set(start as f32);
                    }
                    "SECTION MOVED LEFT".to_owned()
                }
                "copy" => {
                    if core.arranger_section_copy(start, end, end) == 0 {
                        self.set_transport_feedback(
                            "Could not edit this section; check crossing or locked regions"
                                .to_owned(),
                        );
                        return false;
                    }
                    "SECTION DUPLICATED".to_owned()
                }
                "copy_to_playhead" => {
                    let target = f64::from(self.playhead_beats.get());
                    if !target.is_finite()
                        || target < 0.0
                        || (target >= start - 1.0e-4 && target < end - 1.0e-4)
                    {
                        self.set_transport_feedback(
                            "Move the playhead outside the cycle range".to_owned(),
                        );
                        return false;
                    }
                    if core.arranger_section_copy(start, end, target) == 0 {
                        self.set_transport_feedback(
                            "Could not edit this section; check crossing or locked regions"
                                .to_owned(),
                        );
                        return false;
                    }
                    "SECTION COPIED TO PLAYHEAD".to_owned()
                }
                "delete" => {
                    if !core.arranger_section_delete(start, end) {
                        self.set_transport_feedback(
                            "Could not edit this section; check crossing or locked regions"
                                .to_owned(),
                        );
                        return false;
                    }
                    "SECTION DELETED".to_owned()
                }
                _ => return false,
            }
        };
        self.refresh_arrange_state(core);
        self.status.set(message);
        true
    }

    /// Splits the selected audio clip at the playhead beat (Ctrl+E /
    /// Arrange menu) when the playhead lies strictly inside the clip,
    /// using the same Core split_region call as the context menu.
    /// Arrange menu / context clip fill: repeats the primary selected
    /// audio clip forward by its own length until the cycle end,
    /// inside one undo transaction (max 256 copies).
    fn fill_cycle_with_selected_clip_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some((track_id, clip_id)) = self.selected_clip.get() else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        let Some((midi, start_beat, length_beats, locked)) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| (clip.midi, clip.start_beat, clip.length_beats, clip.locked))
        }) else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        if midi || clip_id <= 0 {
            self.set_transport_feedback("Fill cycle supports audio clips".to_owned());
            return false;
        }
        if locked {
            self.set_transport_feedback("Selected clip is locked".to_owned());
            return false;
        }
        let cycle_start = self.cycle_start_beats.get();
        let cycle_end = self.cycle_end_beats.get();
        if cycle_end <= cycle_start + 1.0e-4 {
            self.set_transport_feedback("Set the cycle range first".to_owned());
            return false;
        }
        let length = f64::from(length_beats);
        if !length.is_finite() || length <= 1.0e-4 {
            self.set_transport_feedback("Clip has no length to repeat".to_owned());
            return false;
        }
        let mut cursor = f64::from(start_beat) + length;
        let mut positions = Vec::new();
        while cursor < f64::from(cycle_end) - 1.0e-4 && positions.len() < 256 {
            positions.push(cursor as f32);
            cursor += length;
        }
        if positions.is_empty() {
            self.set_transport_feedback("Clip starts after cycle end".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Fill Cycle with Clip");
        let mut made = 0usize;
        for position in positions {
            if core.duplicate_region(track_id, clip_id as u32, f64::from(position)) == 0 {
                let _ = core.abort_undo_transaction();
                self.refresh_arrange_state(core);
                self.set_transport_feedback("FILL CYCLE FAILED".to_owned());
                return false;
            }
            made += 1;
        }
        let ended = end_undo_checked(core, "Fill cycle", |msg| self.set_transport_feedback(msg));
        self.refresh_arrange_state(core);
        if ended {
            self.status.set(format!("FILLED CYCLE WITH {made} COPIES"));
            true
        } else {
            false
        }
    }

    /// Shift+Delete in ARRANGE / Arrange menu / context: removes every
    /// selected unlocked audio clip and pulls later clips on the same
    /// track left by the removed durations, inside one undo transaction.
    fn ripple_delete_selected_clips_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks_snapshot = self.tracks.get();
        let mut plans: Vec<(u32, Vec<u32>, Vec<(u32, f64)>)> = Vec::new();
        let mut removed_total = 0usize;
        let mut skipped_locked = 0usize;
        let mut skipped_midi = 0usize;
        for track in &tracks_snapshot {
            let mut removed_ranges: Vec<(f32, f32)> = Vec::new();
            let mut removed_ids: Vec<u32> = Vec::new();
            for (track_id, clip_id) in &effective {
                if *track_id != track.id {
                    continue;
                }
                let Some(clip) = track.clips.iter().find(|clip| clip.id == *clip_id) else {
                    continue;
                };
                if clip.locked {
                    skipped_locked += 1;
                    continue;
                }
                if clip.midi || clip.id <= 0 {
                    skipped_midi += 1;
                    continue;
                }
                removed_ranges.push((clip.start_beat, clip.length_beats.max(0.0)));
                removed_ids.push(clip.id as u32);
            }
            if removed_ids.is_empty() {
                continue;
            }
            let mut moves: Vec<(u32, f64)> = Vec::new();
            for clip in &track.clips {
                if removed_ids.contains(&(clip.id as u32)) {
                    continue;
                }
                if clip.locked || clip.midi || clip.id <= 0 {
                    continue;
                }
                let shift: f32 = removed_ranges
                    .iter()
                    .filter(|(start, _)| *start < clip.start_beat - 1.0e-4)
                    .map(|(_, length)| *length)
                    .sum();
                if shift > 1.0e-4 {
                    let new_start = (clip.start_beat - shift).max(0.0);
                    if (new_start - clip.start_beat).abs() > 1.0e-4 {
                        moves.push((clip.id as u32, f64::from(new_start)));
                    }
                }
            }
            moves.sort_by(|a, b| a.1.total_cmp(&b.1));
            removed_total += removed_ids.len();
            plans.push((track.id, removed_ids, moves));
        }
        if removed_total == 0 {
            self.set_transport_feedback(
                if skipped_locked > 0 {
                    "Ripple delete skipped locked clips"
                } else if skipped_midi > 0 {
                    "Ripple delete supports audio clips"
                } else {
                    "No clip selected"
                }
                .to_owned(),
            );
            return false;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Ripple Delete Clips");
        for (track_id, removed_ids, moves) in &plans {
            for clip_id in removed_ids {
                if !core.remove_region(*track_id, *clip_id) {
                    abort_undo_checked(core, "Ripple delete", |msg| {
                        self.set_transport_feedback(msg)
                    });
                    self.refresh_arrange_state(core);
                    return false;
                }
            }
            for (clip_id, new_start) in moves {
                if !core.move_region(*track_id, *clip_id, *new_start) {
                    abort_undo_checked(core, "Ripple delete", |msg| {
                        self.set_transport_feedback(msg)
                    });
                    self.refresh_arrange_state(core);
                    return false;
                }
            }
        }
        let ended = end_undo_checked(core, "Ripple delete", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            self.selected_clip.set(None);
            self.selected_clips.set(Vec::new());
            self.selected_midi_onsets.set(None);
            self.status.set(if removed_total == 1 {
                "CLIP RIPPLE DELETED".to_owned()
            } else {
                format!("{removed_total} CLIPS RIPPLE DELETED")
            });
            true
        } else {
            false
        }
    }
}
