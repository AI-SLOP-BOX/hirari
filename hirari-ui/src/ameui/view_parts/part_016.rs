

impl HirariAmeApp {


    /// Ctrl/Cmd+Alt+Shift+N in the MIDI editor: appends copies of the
    /// selected on-track notes at the snapped playhead (relative layout
    /// preserved), selects the copies and reports N NOTES DUPLICATED TO
    /// PLAYHEAD inside one keyboard_replace_notes undo entry.
    fn duplicate_selected_notes_to_playhead_keyboard(&self) -> bool {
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
        let origin = self.clipboard_snapped_playhead() as f32;
        let pasted: Vec<PianoNote> = valid
            .iter()
            .map(|index| {
                let mut note = existing[*index].clone();
                note.start_beat = origin + (note.start_beat - min_start).max(0.0);
                note
            })
            .collect();
        let count = pasted.len();
        let mut notes = existing.clone();
        notes.extend(pasted.iter().cloned());
        if self.keyboard_replace_notes(notes) {
            let republished = self.piano_notes.get();
            let mut claimed = vec![false; republished.len()];
            let mut found: Vec<usize> = Vec::new();
            for expected in &pasted {
                let hit = republished.iter().enumerate().find(|(index, note)| {
                    !claimed[*index]
                        && note.track_id == expected.track_id
                        && note.pitch == expected.pitch
                        && note.velocity == expected.velocity
                        && note.articulation == expected.articulation
                        && (note.start_beat - expected.start_beat).abs() < 0.01
                        && (note.length_beats - expected.length_beats).abs() < 0.01
                });
                if let Some((index, _)) = hit {
                    claimed[index] = true;
                    found.push(index);
                }
            }
            found.sort_unstable();
            if let Some(primary) = found.first().copied() {
                self.selected_note.set(Some(primary));
                self.selected_notes
                    .set(found.iter().skip(1).copied().collect());
            }
            self.status
                .set(format!("{count} NOTES DUPLICATED TO PLAYHEAD"));
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+X in the MIDI editor: clears every expression
    /// curve on the effective note selection inside one undo
    /// transaction, then republishes the roll.
    fn clear_selected_note_expression_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Note expression clear FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        let existing = self.piano_notes.get();
        let selected = self.keyboard_effective_selected_notes();
        if selected.is_empty() || track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let targets: Vec<PianoNote> = selected
            .into_iter()
            .filter_map(|index| existing.get(index).cloned())
            .filter(|note| note.track_id == track_id && !note.note_expression.is_empty())
            .collect();
        if targets.is_empty() {
            self.status
                .set("NO NOTE EXPRESSION ON SELECTION".to_owned());
            return false;
        }
        core.begin_undo_transaction("Edit MIDI Notes");
        let mut cleared = 0usize;
        for note in &targets {
            let start = core.beats_to_samples(f64::from(note.start_beat.max(0.0)));
            if core.clear_midi_note_expression(track_id, start, note.pitch) {
                cleared += 1;
            }
        }
        if cleared == 0 {
            let _ = core.abort_undo_transaction();
            self.set_transport_feedback("Note expression clear FAILED".to_owned());
            return false;
        }
        let ended = end_undo_checked(core, "Note expression clear", |msg| {
            self.set_transport_feedback(msg)
        });
        republish_notes_from_engine(core, &self.piano_notes);
        self.dirty_piano
            .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        self.status
            .set(format!("{cleared} NOTES NOTE EXPRESSION CLEARED"));
        ended
    }

    /// Ctrl/Cmd+Alt+Shift+R in the MIDI editor: writes the current
    /// track note-expression curves into its clip controller lanes
    /// (same Core call as the Note Expression card RENDER TO LANES
    /// button). Controller lanes are not undoable, so the status line
    /// reports exactly how many lanes and points were written.
    fn render_note_expression_to_lanes_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Note expression render FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        let summary: Option<serde_json::Value> = serde_json::from_str(
            &core.render_midi_note_expression_to_controller_lanes_json(track_id),
        )
        .ok();
        let Some(summary) = summary.filter(|summary| summary["ok"] == serde_json::json!(true))
        else {
            self.set_transport_feedback("Note expression render FAILED".to_owned());
            return false;
        };
        let points = summary["converted_points"].as_u64().unwrap_or(0);
        let lanes = summary["lanes_written"].as_u64().unwrap_or(0);
        let unmapped = summary["unmapped_curves"].as_u64().unwrap_or(0);
        self.dirty_piano
            .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        self.status.set(if unmapped > 0 {
            format!("NOTE EXPR RENDERED · {points} PTS / {lanes} LANES / {unmapped} UNMAPPED")
        } else {
            format!("NOTE EXPR RENDERED · {points} PTS / {lanes} LANES")
        });
        true
    }

    /// Duplicates one track through Core (one Duplicate Track undo
    /// entry), refreshes the mirror and selects the copy with its clip
    /// selection cleared. Shared by the Track menu, context menu and
    /// Ctrl/Cmd+Alt+D.
    fn duplicate_track_by_id(&self, track_id: u32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let new_id = core.duplicate_track(track_id);
        if new_id == 0 {
            self.set_transport_feedback("Could not duplicate track".to_owned());
            return;
        }
        self.refresh_arrange_state(core);
        self.piano_track.set(new_id);
        self.selected_clip.set(None);
        self.selected_clips.set(Vec::new());
        let name = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == new_id)
                .map(|track| track.name.clone())
                .unwrap_or_default()
        });
        self.status.set(if name.trim().is_empty() {
            "TRACK DUPLICATED".to_owned()
        } else {
            format!("TRACK DUPLICATED · {}", name.trim())
        });
    }

    /// Mix menu reset: selected track volume to unity (0 dB).
    fn reset_selected_mixer_volume(&self) {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        if core.set_volume(selected, 1.0) {
            self.refresh_arrange_state(core);
            self.status.set("TRACK VOLUME 1.00".to_owned());
        } else {
            self.set_transport_feedback("Could not set track volume".to_owned());
        }
    }

    /// Mix menu reset: selected track pan centered.
    fn reset_selected_mixer_pan(&self) {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        if core.set_pan(selected, 0.0) {
            self.refresh_arrange_state(core);
            self.status.set("TRACK PAN +0.00".to_owned());
        } else {
            self.set_transport_feedback("Could not set track pan".to_owned());
        }
    }

    /// Undo History command: opens the PROJECT workspace where the
    /// live UNDO HISTORY card paints, keeping the current selection and
    /// reporting on the status line.
    fn open_undo_history_action(&self) {
        self.show_undo_history_overlay.set(true);
        self.show_spotlight.set(false);
        self.status.set("UNDO HISTORY".to_owned());
    }

    /// Show All Hidden Tracks (Track menu): clears the hidden flag on
    /// every hidden track via the Core diagnostic setter and republishes
    /// the arrangement mirror. Reports when there is nothing hidden.
    fn show_all_hidden_tracks_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        let hidden: Vec<u32> = self.tracks.with(|tracks| {
            tracks
                .iter()
                .filter(|track| track.hidden)
                .map(|track| track.id)
                .collect()
        });
        if hidden.is_empty() {
            self.status.set("NO HIDDEN TRACKS".to_owned());
            return true;
        }
        let mut ok = true;
        for track_id in &hidden {
            ok &= diagnostic_ok(&core.set_track_hidden_diagnostic_json(*track_id, false));
        }
        self.refresh_arrange_state(core);
        if ok {
            self.status.set(format!("{} TRACKS SHOWN", hidden.len()));
        } else {
            self.set_transport_feedback("Could not show every hidden track".to_owned());
        }
        ok
    }

    /// Toggles one clip's reverse flag through Core set_region_reverse
    /// (audio regions only), refreshes the mirror and reports.
    fn toggle_ctx_clip_reverse(&self, track_id: u32, clip_id: i32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some((reverse, midi, locked)) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| (clip.reverse, clip.midi, clip.locked))
        }) else {
            self.set_transport_feedback("No clip selected".to_owned());
            return;
        };
        if midi || clip_id <= 0 {
            self.set_transport_feedback("Reverse clip supports audio clips".to_owned());
            return;
        }
        if locked {
            self.set_transport_feedback("Selected clip is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let next = !reverse;
        if core.set_region_reverse(track_id, clip_id as u32, next) {
            self.refresh_arrange_state(core);
            self.status.set(
                if next {
                    "CLIP REVERSED"
                } else {
                    "CLIP UNREVERSED"
                }
                .to_owned(),
            );
        } else {
            self.set_transport_feedback("Could not reverse clip".to_owned());
        }
    }

    /// Toggles one clip's lock flag through Core set_region_locked,
    /// refreshes the mirror and reports LOCKED/UNLOCKED.
    fn toggle_ctx_clip_lock(&self, track_id: u32, clip_id: i32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(locked) = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| clip.locked)
        }) else {
            self.set_transport_feedback("No clip selected".to_owned());
            return;
        };
        let Some(core) = &self.core else { return };
        let next = !locked;
        if core.set_region_locked(track_id, clip_id as u32, next) {
            self.refresh_arrange_state(core);
            self.status
                .set(if next { "CLIP LOCKED" } else { "CLIP UNLOCKED" }.to_owned());
        } else {
            self.set_transport_feedback("Could not change clip lock".to_owned());
        }
    }

    /// Ctrl/Cmd+Shift+R in ARRANGE: toggles reverse on every selected
    /// audio clip (Midi/locked clips are skipped; all-reversed becomes
    /// unreverse).
    fn toggle_selected_clips_reverse_action(&self) -> bool {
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
            self.toggle_ctx_clip_reverse(track_id, clip_id);
            return true;
        }
        let states: Vec<(u32, i32, bool)> = self.tracks.with(|tracks| {
            effective
                .iter()
                .filter_map(|(track_id, clip_id)| {
                    tracks
                        .iter()
                        .find(|track| track.id == *track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                        .filter(|clip| !clip.midi && clip.id > 0 && !clip.locked)
                        .map(|clip| (*track_id, *clip_id, clip.reverse))
                })
                .collect()
        });
        if states.is_empty() {
            self.set_transport_feedback("Reverse clip supports audio clips".to_owned());
            return false;
        }
        let target = !states.iter().all(|state| state.2);
        let Some(core) = &self.core else { return false };
        let mut changed = 0usize;
        for (track_id, clip_id, _) in &states {
            if core.set_region_reverse(*track_id, *clip_id as u32, target) {
                changed += 1;
            }
        }
        if changed == 0 {
            self.set_transport_feedback("Could not reverse clips".to_owned());
            return false;
        }
        self.refresh_arrange_state(core);
        self.status.set(if target {
            format!("{changed} CLIPS REVERSED")
        } else {
            format!("{changed} CLIPS UNREVERSED")
        });
        true
    }

    /// Ctrl/Cmd+Shift+L in ARRANGE: locks or unlocks every selected clip
    /// (all-locked becomes unlock).
    fn toggle_selected_clips_lock_action(&self) -> bool {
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
            self.toggle_ctx_clip_lock(track_id, clip_id);
            return true;
        }
        let states: Vec<(u32, i32, bool)> = self.tracks.with(|tracks| {
            effective
                .iter()
                .filter_map(|(track_id, clip_id)| {
                    tracks
                        .iter()
                        .find(|track| track.id == *track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                        .map(|clip| (*track_id, *clip_id, clip.locked))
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
        for (track_id, clip_id, _) in &states {
            if core.set_region_locked(*track_id, *clip_id as u32, target) {
                changed += 1;
            }
        }
        if changed == 0 {
            self.set_transport_feedback("Could not change clip lock".to_owned());
            return false;
        }
        self.refresh_arrange_state(core);
        self.status.set(if target {
            format!("{changed} CLIPS LOCKED")
        } else {
            format!("{changed} CLIPS UNLOCKED")
        });
        true
    }

    fn toggle_selected_clip_reverse_action(&self) -> bool {
        let Some((track_id, clip_id)) = self.selected_clip.get() else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        self.toggle_ctx_clip_reverse(track_id, clip_id);
        true
    }

    fn toggle_selected_clip_lock_action(&self) -> bool {
        let Some((track_id, clip_id)) = self.selected_clip.get() else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        self.toggle_ctx_clip_lock(track_id, clip_id);
        true
    }

    /// Shift+I / Shift+O: set the cycle start or end locator at the
    /// playhead (opening a four-beat default span when the other
    /// locator would invert the range).
    fn set_cycle_locator_keyboard(&self, start: bool) {
        let playhead = f64::from(self.playhead_beats.get());
        if !playhead.is_finite() || playhead < 0.0 {
            return;
        }
        let current_start = f64::from(self.cycle_start_beats.get());
        let current_end = f64::from(self.cycle_end_beats.get());
        let (new_start, new_end) = if start {
            if current_end > playhead + 1.0e-4 {
                (playhead, current_end)
            } else {
                (playhead, playhead + 4.0)
            }
        } else if current_start < playhead - 1.0e-4 {
            (current_start, playhead)
        } else {
            ((playhead - 4.0).max(0.0), playhead)
        };
        let Some(core) = &self.core else { return };
        if core.set_cycle_range(
            core.beats_to_samples(new_start),
            core.beats_to_samples(new_end),
            true,
        ) {
            self.loop_enabled.set(true);
            self.cycle_start_beats.set(new_start as f32);
            self.cycle_end_beats.set(new_end as f32);
            self.status
                .set(format!("CYCLE RANGE {new_start:.2}–{new_end:.2}"));
        } else {
            self.set_transport_feedback("Set loop range FAILED".to_owned());
        }
    }

    /// I / O keys: set the punch-in or punch-out locator at the
    /// playhead (the transport Set In / Set Out buttons' keyboard path).
    fn set_punch_point_keyboard(&self, punch_in: bool) {
        use crate::ameui::cards::transport::punch_point_label;
        if self.recording_active.get() {
            return;
        }
        let Some(core) = &self.core else { return };
        let playhead = core.get_playhead();
        if punch_in {
            let out = core.punch_end_sample().filter(|end| *end > playhead);
            let cleared = out.is_none() && core.punch_end_sample().is_some();
            if core.set_punch_points(Some(playhead), out, core.is_punch_enabled()) {
                let mut message = format!(
                    "Punch in {playhead} · out {}",
                    punch_point_label(core.punch_end_sample())
                );
                if cleared {
                    message.push_str(" · punch out cleared");
                }
                self.set_transport_feedback(message);
            } else {
                self.set_transport_feedback(
                    "Punch in not set: move the playhead before punch-out, or disable punch first"
                        .to_owned(),
                );
            }
        } else {
            let start = core.punch_start_sample().filter(|start| *start < playhead);
            let cleared = start.is_none() && core.punch_start_sample().is_some();
            if core.set_punch_points(start, Some(playhead), core.is_punch_enabled()) {
                let mut message = format!(
                    "Punch out {playhead} · in {}",
                    punch_point_label(core.punch_start_sample())
                );
                if cleared {
                    message.push_str(" · punch in cleared");
                }
                self.set_transport_feedback(message);
            } else {
                self.set_transport_feedback(
                    "Punch out not set: move the playhead after punch-in, or disable punch first"
                        .to_owned(),
                );
            }
        }
    }

    /// P key: toggles punch recording on the current punch locators.
    fn toggle_punch_keyboard(&self) {
        use crate::ameui::cards::transport::punch_point_label;
        if self.recording_active.get() {
            return;
        }
        let Some(core) = &self.core else { return };
        let target = !core.is_punch_enabled();
        if core.set_punch_points(core.punch_start_sample(), core.punch_end_sample(), target) {
            self.set_transport_feedback(format!(
                "Punch {} · in {} · out {}",
                if target { "on" } else { "off" },
                punch_point_label(core.punch_start_sample()),
                punch_point_label(core.punch_end_sample())
            ));
        } else {
            self.set_transport_feedback(
                "Punch could not be enabled: set punch in and out first".to_owned(),
            );
        }
    }

    /// Arrange menu / context clip reset: returns clip gain to unity
    /// (0 dB) as one undo transaction.
    fn reset_selected_clip_gain_action(&self) -> bool {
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
        let mut already = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.locked {
                skipped += 1;
                continue;
            }
            if (clip.gain - 1.0).abs() < 1.0e-5 {
                already += 1;
                continue;
            }
            plans.push((*track_id, clip.id as u32));
        }
        if plans.is_empty() {
            if already > 0 {
                self.status.set(if already == 1 {
                    "CLIP GAIN UNITY".to_owned()
                } else {
                    format!("{already} CLIPS GAIN UNITY")
                });
            } else if skipped > 0 {
                self.set_transport_feedback("Selected clips are locked".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Reset Clip Gain");
        for (track_id, clip_id) in &plans {
            if !core.set_region_gain(*track_id, *clip_id, 1.0) {
                let _ = core.abort_undo_transaction();
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP GAIN RESET REJECTED".to_owned());
                return false;
            }
        }
        let _ = core.end_undo_transaction();
        self.refresh_arrange_state(core);
        let mut message = if plans.len() == 1 && effective.len() == 1 {
            "CLIP GAIN RESET".to_owned()
        } else {
            format!("{} CLIPS GAIN RESET", plans.len())
        };
        if skipped > 0 {
            message.push_str(&format!(" · {skipped} SKIPPED"));
        }
        self.status.set(message);
        true
    }
}
