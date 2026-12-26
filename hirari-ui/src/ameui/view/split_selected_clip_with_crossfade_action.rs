

impl HirariAmeApp {


    /// Ctrl/Cmd+Alt+Shift+E / Arrange menu: splits every selected audio
    /// clip that straddles the playhead at that beat with an automatic 5
    /// percent symmetric crossfade on the new boundary, all inside one
    /// Split Clips with Crossfade undo transaction.
    fn split_selected_clip_with_crossfade_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let beat = f64::from(self.playhead_beats.get());
        let mut targets: Vec<(u32, i32)> = Vec::new();
        let mut skipped = 0usize;
        self.tracks.with(|tracks| {
            for (track_id, clip_id) in &effective {
                let Some(clip) = tracks
                    .iter()
                    .find(|track| track.id == *track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                else {
                    skipped += 1;
                    continue;
                };
                if clip.midi || clip.id <= 0 || clip.locked {
                    skipped += 1;
                    continue;
                }
                let start = f64::from(clip.start_beat);
                let end = f64::from(clip.start_beat + clip.length_beats);
                if beat > start + 1.0e-4 && beat < end - 1.0e-4 {
                    targets.push((*track_id, *clip_id));
                } else {
                    skipped += 1;
                }
            }
        });
        if targets.is_empty() {
            self.set_transport_feedback(if skipped == effective.len() {
                "Playhead must be inside the selected audio clip".to_owned()
            } else {
                "No splittable audio clip at playhead".to_owned()
            });
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Split with crossfade FAILED".to_owned());
            return false;
        };
        core.begin_undo_transaction("Split Clips with Crossfade");
        let mut failed = false;
        for (track_id, clip_id) in &targets {
            if !core.split_region_with_auto_crossfade(*track_id, *clip_id as u32, beat, 0.05) {
                failed = true;
                break;
            }
        }
        if failed {
            abort_undo_checked(core, "Split with crossfade", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            return false;
        }
        let ended = end_undo_checked(core, "Split with crossfade", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            self.status.set(if targets.len() == 1 {
                format!("CLIP SPLIT AT {beat:.2} BEATS WITH CROSSFADE")
            } else {
                format!(
                    "{} CLIPS SPLIT AT {beat:.2} BEATS WITH CROSSFADE",
                    targets.len()
                )
            });
        }
        ended
    }

    /// Splits the selected audio clip(s) at the playhead beat (Ctrl+E /
    /// Arrange menu). One clip keeps the single-clip status; multiple
    /// selected clips split inside one undo transaction.
    fn split_selected_clip_at_playhead_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let beat = f64::from(self.playhead_beats.get());
        let mut targets: Vec<(u32, i32)> = Vec::new();
        let mut skipped = 0usize;
        self.tracks.with(|tracks| {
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
                let end = f64::from(clip.start_beat + clip.length_beats);
                if beat > start + 1.0e-4 && beat < end - 1.0e-4 {
                    targets.push((*track_id, *clip_id));
                } else {
                    skipped += 1;
                }
            }
        });
        if targets.is_empty() {
            self.set_transport_feedback("Playhead must be inside the selected clip".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("CLIP SPLIT FAILED".to_owned());
            return false;
        };
        if targets.len() == 1 && effective.len() == 1 {
            let (track_id, clip_id) = targets[0];
            if !core.split_region(track_id, clip_id as u32, beat) {
                self.set_transport_feedback("CLIP SPLIT FAILED".to_owned());
                return false;
            }
            self.refresh_arrange_state(core);
            self.status.set(format!("CLIP SPLIT AT {beat:.2} BEATS"));
            return true;
        }
        core.begin_undo_transaction("Split Selected Clips");
        for (track_id, clip_id) in &targets {
            if !core.split_region(*track_id, *clip_id as u32, beat) {
                abort_undo_checked(core, "Split clips", |msg| self.set_transport_feedback(msg));
                self.refresh_arrange_state(core);
                return false;
            }
        }
        let ended = end_undo_checked(core, "Split clips", |msg| self.set_transport_feedback(msg));
        self.refresh_arrange_state(core);
        if ended {
            let mut message = format!("{} CLIPS SPLIT AT {beat:.2} BEATS", targets.len());
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SKIPPED"));
            }
            self.status.set(message);
            true
        } else {
            false
        }
    }

    /// Record-arm toggle for the selected track (A key / Track menu),
    /// using the same Core setter as the context menu and mirroring
    /// the applied state in the status line.
    /// Ctrl/Cmd+Alt+Shift+Up/Down (Track menu Move Selected Track):
    /// reorders the selected track in the engine table with one undo
    /// entry that restores the previous order.
    fn move_selected_track_action(&self, direction: i32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let Some(index) = tracks.iter().position(|track| track.id == selected) else {
            self.set_transport_feedback("Track not found".to_owned());
            return false;
        };
        let target = index as i32 + direction.signum();
        if target < 0 {
            self.status.set("TRACK AT TOP".to_owned());
            return true;
        }
        if target >= tracks.len() as i32 {
            self.status.set("TRACK AT BOTTOM".to_owned());
            return true;
        }
        let Some(core) = &self.core else { return false };
        if core.move_track(selected, target as usize) {
            self.refresh_arrange_state(core);
            self.status.set(
                if direction < 0 {
                    "TRACK MOVED UP"
                } else {
                    "TRACK MOVED DOWN"
                }
                .to_owned(),
            );
            true
        } else {
            self.set_transport_feedback("Could not move track".to_owned());
            false
        }
    }

    fn toggle_selected_track_arm(&self) {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return;
        }
        let Some(track) = self
            .tracks
            .get()
            .into_iter()
            .find(|track| track.id == selected)
        else {
            self.status.set("No track selected".to_owned());
            return;
        };
        let Some(core) = &self.core else { return };
        let next = !track.record_armed;
        if core.set_track_armed(selected, next) {
            self.refresh_arrange_state(core);
            self.status.set(
                if next {
                    "TRACK ARMED"
                } else {
                    "TRACK DISARMED"
                }
                .to_owned(),
            );
        } else {
            self.set_transport_feedback("Could not arm track".to_owned());
        }
    }

    /// Phase-invert toggle for the selected track (Track menu),
    /// mirroring the Core polarity flag and reporting ON/OFF.
    fn toggle_selected_track_phase(&self) {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return;
        }
        let Some(track) = self
            .tracks
            .get()
            .into_iter()
            .find(|track| track.id == selected)
        else {
            self.status.set("No track selected".to_owned());
            return;
        };
        let Some(core) = &self.core else { return };
        let next = !track.phase_inverted;
        if core.set_phase_invert(selected, next) {
            self.refresh_arrange_state(core);
            self.status.set(
                if next {
                    "TRACK PHASE INVERTED ON"
                } else {
                    "TRACK PHASE INVERTED OFF"
                }
                .to_owned(),
            );
        } else {
            self.set_transport_feedback("Could not set track phase".to_owned());
        }
    }

    /// Arrow-key track selection in ARRANGE/MIXER: Up/Down moves the
    /// selected track to the previous/next row without wrapping and
    /// clears any clip selection so the next edit targets what the
    /// inspector shows. On the Mixer page the selected strip is also
    /// centered in the horizontal strip viewport so keyboard navigation
    /// follows the highlighted channel.
    /// Ctrl/Cmd+Alt+Left/Right in ARRANGE: moves the clip selection to
    /// the previous/next visible clip in time order (start beat, then
    /// track/clip id), switching the selected track with it so every
    /// clip keyboard shortcut acts on the newly selected clip.
    fn select_adjacent_clip_keyboard(&self, direction: i32) {
        let tracks = visible_arrange_tracks(self.tracks.get());
        let mut entries: Vec<(f32, u32, i32)> = tracks
            .iter()
            .flat_map(|track| {
                track
                    .clips
                    .iter()
                    .map(move |clip| (clip.start_beat, track.id, clip.id))
            })
            .collect();
        entries.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        if entries.is_empty() {
            self.status.set("NO CLIPS".to_owned());
            return;
        }
        let current = self.selected_clip.get().and_then(|(track_id, clip_id)| {
            entries
                .iter()
                .position(|entry| entry.1 == track_id && entry.2 == clip_id)
        });
        let next_index = match current {
            Some(index) => (index as i32 + direction).clamp(0, entries.len() as i32 - 1) as usize,
            None if direction > 0 => 0,
            None => entries.len() - 1,
        };
        let (start_beat, track_id, clip_id) = entries[next_index];
        let (name, onsets) = self
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                    .map(|clip| (clip.name.clone(), clip.midi_onsets))
            })
            .unwrap_or_default();
        self.selected_clips.set(Vec::new());
        self.selected_clip.set(Some((track_id, clip_id)));
        self.selected_midi_onsets.set(onsets);
        self.piano_track.set(track_id);
        let label = if name.trim().is_empty() {
            format!("CLIP {clip_id}")
        } else {
            elide_browser_label(&name, 24)
        };
        self.status
            .set(format!("CLIP SELECTED: {label} @ {start_beat:.2} BEATS"));
    }

    /// Ctrl/Cmd+Alt+Shift+Left/Right in MIDI: keeps the current
    /// selection and adds the adjacent note as the new primary (sorted
    /// onset/pitch order), so ranges can be built from the keyboard.
    fn extend_adjacent_note_selection_keyboard(&self, direction: i32) {
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.status.set("NO NOTES".to_owned());
            return;
        }
        let notes = self.piano_notes.get();
        let mut entries: Vec<(f32, u8, usize)> = notes
            .iter()
            .enumerate()
            .filter(|(_, note)| note.track_id == track_id)
            .map(|(index, note)| (note.start_beat, note.pitch, index))
            .collect();
        entries.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        if entries.is_empty() {
            self.status.set("NO NOTES".to_owned());
            return;
        }
        let Some(current_pos) = self
            .selected_note
            .get()
            .and_then(|selected| entries.iter().position(|entry| entry.2 == selected))
        else {
            self.select_adjacent_note_keyboard(direction);
            return;
        };
        let next_index =
            (current_pos as i32 + direction).clamp(0, entries.len() as i32 - 1) as usize;
        if next_index == current_pos {
            self.status.set("END OF NOTES".to_owned());
            return;
        }
        let old_index = entries[current_pos].2;
        let new_index = entries[next_index].2;
        let mut extras = self.selected_notes.get();
        if !extras.contains(&old_index) {
            extras.push(old_index);
        }
        extras.retain(|index| *index != new_index);
        extras.sort_unstable();
        extras.dedup();
        self.selected_note.set(Some(new_index));
        self.selected_notes.set(extras);
        let (start_beat, pitch, _) = entries[next_index];
        let count = self.selected_notes.get().len() + 1;
        self.status.set(format!(
            "NOTE SELECTED: PITCH {pitch} @ {start_beat:.2} BEATS · {count} SELECTED"
        ));
    }

    /// Ctrl/Cmd+Alt+Shift+Left/Right in ARRANGE: keeps the current
    /// clip selection and adds the adjacent clip as the new primary.
    fn extend_adjacent_clip_selection_keyboard(&self, direction: i32) {
        let tracks = visible_arrange_tracks(self.tracks.get());
        let mut entries: Vec<(f32, u32, i32)> = tracks
            .iter()
            .flat_map(|track| {
                track
                    .clips
                    .iter()
                    .map(move |clip| (clip.start_beat, track.id, clip.id))
            })
            .collect();
        entries.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        if entries.is_empty() {
            self.status.set("NO CLIPS".to_owned());
            return;
        }
        let Some(current_pos) = self.selected_clip.get().and_then(|(track_id, clip_id)| {
            entries
                .iter()
                .position(|entry| entry.1 == track_id && entry.2 == clip_id)
        }) else {
            self.select_adjacent_clip_keyboard(direction);
            return;
        };
        let next_index =
            (current_pos as i32 + direction).clamp(0, entries.len() as i32 - 1) as usize;
        if next_index == current_pos {
            self.status.set("END OF CLIPS".to_owned());
            return;
        }
        let (_, old_track, old_clip) = entries[current_pos];
        let (start_beat, track_id, clip_id) = entries[next_index];
        let mut extras = self.selected_clips.get();
        if !extras.contains(&(old_track, old_clip)) {
            extras.push((old_track, old_clip));
        }
        extras.retain(|pair| *pair != (track_id, clip_id));
        extras.sort_unstable();
        extras.dedup();
        self.selected_clips.set(extras);
        self.selected_clip.set(Some((track_id, clip_id)));
        let (name, onsets) = self
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                    .map(|clip| (clip.name.clone(), clip.midi_onsets))
            })
            .unwrap_or_default();
        self.selected_midi_onsets.set(onsets);
        self.piano_track.set(track_id);
        let label = if name.trim().is_empty() {
            format!("CLIP {clip_id}")
        } else {
            elide_browser_label(&name, 24)
        };
        let count = self.selected_clips.get().len() + 1;
        self.status.set(format!(
            "CLIP SELECTED: {label} @ {start_beat:.2} BEATS · {count} SELECTED"
        ));
    }

    /// Alt+Shift+Up/Down or Alt+Shift+Left/Right in MIXER: resets the
    /// selected track's volume to 1.00 or pan to center.
    fn reset_selected_mixer_track_keyboard(&self, volume: bool) {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        if volume {
            if core.set_volume(selected, 1.0) {
                self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
                self.status.set("TRACK VOLUME 1.00".to_owned());
            } else {
                self.set_transport_feedback("Could not reset track volume".to_owned());
            }
        } else if core.set_pan(selected, 0.0) {
            self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
            self.status.set("TRACK PAN +0.00".to_owned());
        } else {
            self.set_transport_feedback("Could not center track pan".to_owned());
        }
    }

    /// Ctrl/Cmd+Alt+P in ARRANGE: selects the clip under the playhead
    /// (nearest selected track first, then any visible track).
    fn select_clip_at_playhead_keyboard(&self) {
        let beat = self.playhead_beats.get();
        let tracks = visible_arrange_tracks(self.tracks.get());
        let selected_track = self.piano_track.get();
        let find = |track: &crate::ui_shared::arrange_model::ArrangeTrack| {
            track
                .clips
                .iter()
                .find(|clip| {
                    f64::from(clip.start_beat) <= beat
                        && beat < f64::from(clip.start_beat + clip.length_beats)
                })
                .map(|clip| (track.id, clip.clone()))
        };
        let hit = tracks
            .iter()
            .find(|track| track.id == selected_track)
            .and_then(find)
            .or_else(|| tracks.iter().find_map(find));
        let Some((track_id, clip)) = hit else {
            self.status.set("NO CLIP AT PLAYHEAD".to_owned());
            return;
        };
        self.selected_clips.set(Vec::new());
        self.selected_clip.set(Some((track_id, clip.id)));
        self.selected_midi_onsets.set(clip.midi_onsets);
        self.piano_track.set(track_id);
        let label = if clip.name.trim().is_empty() {
            format!("CLIP {}", clip.id)
        } else {
            elide_browser_label(&clip.name, 24)
        };
        self.status.set(format!(
            "CLIP SELECTED: {label} @ {:.2} BEATS",
            clip.start_beat
        ));
    }

    /// Ctrl/Cmd+Alt+Shift+L in MIDI: clears the selected controller
    /// lane (velocity resets notes to default velocity in one undo;
    /// CC/pitch-bend lanes clear through the core replace; note
    /// expression reports that its curves live on notes).
    fn clear_controller_lane_keyboard(&self) {
        use crate::ameui::shell::draw_piano::{
            clear_velocity_lane, piano_controller_lane, piano_controller_lane_region,
            PianoControllerLane,
        };
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = &self.core else { return };
        let lane = piano_controller_lane();
        if lane == PianoControllerLane::Velocity {
            clear_velocity_lane(
                core,
                &self.piano_notes,
                &self.selected_note,
                &self.selected_notes,
                &self.piano_track,
                &self.arrange_locked,
                &self.transport_feedback,
                &self.status,
            );
            return;
        }
        let Some(kind) = lane.kind() else {
            self.status
                .set("NOTE EXPRESSION CLEAR: USE NOTE CURVES".to_owned());
            return;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            return;
        }
        let notes = self.piano_notes.get();
        let region_id = piano_controller_lane_region(&notes, track_id);
        let label = lane.commit_label();
        let status = self.status.clone();
        if engine_checked(
            core.set_clip_controller_events(track_id, region_id, kind, Vec::new()),
            label,
            move |msg| status.set(msg),
        ) {
            self.status
                .set(format!("{label} CLEARED (not undoable): 0 POINTS"));
        }
    }

    /// Ctrl/Cmd+Alt+Shift+P in MIDI: selects every note sharing the
    /// primary note's pitch on the current track.
    fn select_same_pitch_keyboard(&self) {
        let track_id = self.piano_track.get();
        let Some(primary) = self.selected_note.get() else {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        };
        let notes = self.piano_notes.get();
        let Some(pitch) = notes.get(primary).map(|note| note.pitch) else {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        };
        let selected: Vec<usize> = notes
            .iter()
            .enumerate()
            .filter(|(_, note)| note.track_id == track_id && note.pitch == pitch)
            .map(|(index, _)| index)
            .collect();
        let count = selected.len();
        if count == 0 {
            self.status.set("NO NOTES".to_owned());
            return;
        }
        self.selected_note.set(Some(primary));
        self.selected_notes.set(selected);
        self.status
            .set(format!("{count} NOTES OF PITCH {pitch} SELECTED"));
    }

    /// Ctrl/Cmd+Alt+Shift+C: selects every note (MIDI, current track)
    /// or clip (ARRANGE, visible tracks) intersecting the cycle range.
    fn select_in_cycle_keyboard(&self) {
        let start = f64::from(self.cycle_start_beats.get());
        let end = f64::from(self.cycle_end_beats.get());
        if end <= start + 1.0e-6 {
            self.status.set("NO CYCLE RANGE".to_owned());
            return;
        }
        if self.workspace_screen.get() == "ARRANGE" && self.auto_mode.get() {
            let track_id = self.auto_track.get();
            let lane = self.auto_lane.get();
            let tracks = self.tracks.get();
            let points: &[crate::ui_shared::arrange_model::AutomationPoint] = tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| match lane {
                    0 => Some(track.volume_automation.as_slice()),
                    1 => Some(track.pan_automation.as_slice()),
                    lane_index => track
                        .plugin_automation
                        .get((lane_index - 2) as usize)
                        .map(|lane_data| lane_data.points.as_slice()),
                })
                .unwrap_or(&[]);
            let selected: Vec<usize> = points
                .iter()
                .enumerate()
                .filter(|(_, point)| {
                    let beat = f64::from(point.beat);
                    beat >= start - 1.0e-6 && beat < end - 1.0e-6
                })
                .map(|(index, _)| index)
                .collect();
            let count = selected.len();
            if count == 0 {
                self.auto_point.set(None);
                self.auto_points.set(Vec::new());
                self.status.set("NO AUTOMATION POINTS IN CYCLE".to_owned());
                return;
            }
            self.auto_point.set(selected.first().copied());
            self.auto_points.set(selected.into_iter().skip(1).collect());
            self.status
                .set(format!("{count} AUTOMATION POINTS IN CYCLE"));
            return;
        }
        if self.workspace_screen.get() == "MIDI" {
            let track_id = self.piano_track.get();
            if track_id == 0 {
                self.status.set("NO NOTES IN CYCLE".to_owned());
                return;
            }
            let notes = self.piano_notes.get();
            let selected: Vec<usize> = notes
                .iter()
                .enumerate()
                .filter(|(_, note)| {
                    note.track_id == track_id
                        && f64::from(note.start_beat) < end
                        && start < f64::from(note.start_beat + note.length_beats)
                })
                .map(|(index, _)| index)
                .collect();
            let count = selected.len();
            if count == 0 {
                self.status.set("NO NOTES IN CYCLE".to_owned());
                return;
            }
            self.selected_note.set(selected.first().copied());
            self.selected_notes.set(selected);
            self.status.set(format!("{count} NOTES IN CYCLE"));
            return;
        }
        let tracks = visible_arrange_tracks(self.tracks.get());
        let selected: Vec<(u32, i32)> = tracks
            .iter()
            .flat_map(|track| {
                track
                    .clips
                    .iter()
                    .filter(move |clip| {
                        f64::from(clip.start_beat) < end
                            && start < f64::from(clip.start_beat + clip.length_beats)
                    })
                    .map(move |clip| (track.id, clip.id))
            })
            .collect();
        let count = selected.len();
        if count == 0 {
            self.status.set("NO CLIPS IN CYCLE".to_owned());
            return;
        }
        let primary = selected.first().copied();
        let onsets = primary.and_then(|(track_id, clip_id)| {
            self.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                    .and_then(|clip| clip.midi_onsets)
            })
        });
        self.selected_clip.set(primary);
        self.selected_midi_onsets.set(onsets);
        if let Some((track_id, _)) = primary {
            self.piano_track.set(track_id);
        }
        self.selected_clips.set(selected);
        self.status.set(format!("{count} CLIPS IN CYCLE"));
    }
}
