

impl HirariAmeApp {


    /// Ctrl/Cmd+Shift+A: selects every note/clip starting at or after
    /// the playhead (current MIDI track / visible arrangement tracks).
    fn select_from_playhead_keyboard(&self) {
        let playhead = self.playhead_beats.get();
        if self.workspace_screen.get() == "MIDI" {
            let track_id = self.piano_track.get();
            if track_id == 0 {
                self.status.set("NO NOTES FROM PLAYHEAD".to_owned());
                return;
            }
            let notes = self.piano_notes.get();
            let selected: Vec<usize> = notes
                .iter()
                .enumerate()
                .filter(|(_, note)| {
                    note.track_id == track_id && f64::from(note.start_beat) >= playhead - 1.0e-4
                })
                .map(|(index, _)| index)
                .collect();
            let count = selected.len();
            if count == 0 {
                self.status.set("NO NOTES FROM PLAYHEAD".to_owned());
                return;
            }
            self.selected_note.set(selected.first().copied());
            self.selected_notes.set(selected);
            self.status
                .set(format!("{count} NOTES SELECTED FROM PLAYHEAD"));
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
                .filter(|(_, point)| f64::from(point.beat) >= playhead - 1.0e-4)
                .map(|(index, _)| index)
                .collect();
            let count = selected.len();
            if count == 0 {
                self.auto_point.set(None);
                self.auto_points.set(Vec::new());
                self.status
                    .set("NO AUTOMATION POINTS FROM PLAYHEAD".to_owned());
                return;
            }
            self.auto_point.set(selected.first().copied());
            self.auto_points.set(selected.into_iter().skip(1).collect());
            self.status
                .set(format!("{count} AUTOMATION POINTS FROM PLAYHEAD"));
            return;
        }
        let tracks = visible_arrange_tracks(self.tracks.get());
        let selected: Vec<(u32, i32)> = tracks
            .iter()
            .flat_map(|track| {
                track
                    .clips
                    .iter()
                    .filter(move |clip| f64::from(clip.start_beat) >= playhead - 1.0e-4)
                    .map(move |clip| (track.id, clip.id))
            })
            .collect();
        let count = selected.len();
        if count == 0 {
            self.status.set("NO CLIPS FROM PLAYHEAD".to_owned());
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
        self.status
            .set(format!("{count} CLIPS SELECTED FROM PLAYHEAD"));
    }

    /// Ctrl/Cmd+Alt+A: selects every note on the current MIDI track or
    /// every clip on the selected arrangement track.
    fn select_track_content_keyboard(&self) {
        if self.workspace_screen.get() == "ARRANGE" && self.auto_mode.get() {
            let _ = self.select_all_auto_points_keyboard();
            return;
        }
        let track_id = self.piano_track.get();
        if self.workspace_screen.get() == "MIDI" {
            if track_id == 0 {
                self.status.set("NO NOTES".to_owned());
                return;
            }
            let selected: Vec<usize> = self
                .piano_notes
                .get()
                .iter()
                .enumerate()
                .filter(|(_, note)| note.track_id == track_id)
                .map(|(index, _)| index)
                .collect();
            let count = selected.len();
            if count == 0 {
                self.status.set("NO NOTES".to_owned());
                return;
            }
            self.selected_note.set(selected.first().copied());
            self.selected_notes.set(selected);
            self.status.set(format!("{count} NOTES SELECTED"));
            return;
        }
        if track_id == 0 {
            self.status.set("NO CLIPS".to_owned());
            return;
        }
        let selected: Vec<(u32, i32)> = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .map(|track| track.clips.iter().map(|clip| (track.id, clip.id)).collect())
                .unwrap_or_default()
        });
        let count = selected.len();
        if count == 0 {
            self.status.set("NO CLIPS".to_owned());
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
        self.selected_clips.set(selected);
        self.status.set(format!("{count} CLIPS SELECTED"));
    }

    /// Ctrl/Cmd+Alt+Left/Right in MIDI: moves the note selection to the
    /// previous/next note on the current track in onset order (pitch
    /// breaks ties), making it the single primary selection.
    fn select_adjacent_note_keyboard(&self, direction: i32) {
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
        let current = self
            .selected_note
            .get()
            .and_then(|selected| entries.iter().position(|entry| entry.2 == selected));
        let next_index = match current {
            Some(index) => (index as i32 + direction).clamp(0, entries.len() as i32 - 1) as usize,
            None if direction > 0 => 0,
            None => entries.len() - 1,
        };
        let (start_beat, pitch, index) = entries[next_index];
        self.selected_note.set(Some(index));
        self.selected_notes.set(Vec::new());
        self.status.set(format!(
            "NOTE SELECTED: PITCH {pitch} @ {start_beat:.2} BEATS"
        ));
    }

    /// Ctrl/Cmd+Alt+L in MIDI: cycles the controller lane selector
    /// (Velocity -> Pitch Bend -> Mod CC1 -> Expression CC11 -> Note
    /// Expression), bumping the scene revision so the strip repaints.
    fn cycle_controller_lane_keyboard(&self) {
        use crate::ameui::shell::draw_piano::{piano_controller_lane, set_piano_controller_lane};
        let chosen = set_piano_controller_lane(piano_controller_lane().next());
        self.status
            .set(format!("CONTROLLER LANE {}", chosen.label()));
        self.dirty_piano.set((
            self.piano_track.get(),
            self.dirty_piano.get().1.wrapping_add(1),
        ));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
    }

    fn select_adjacent_track_keyboard(&mut self, direction: i32) -> bool {
        let tracks = self.tracks.get();
        if tracks.is_empty() {
            self.status.set("No tracks".to_owned());
            return true;
        }
        let current = self.piano_track.get();
        let index = tracks.iter().position(|track| track.id == current);
        let direction = direction.signum();
        let next = match (index, direction) {
            (Some(index), 1) => (index + 1).min(tracks.len() - 1),
            (Some(index), -1) => index.saturating_sub(1),
            (None, 1) => 0,
            (None, -1) => tracks.len() - 1,
            _ => 0,
        };
        if index == Some(next) {
            self.status.set(
                if direction < 0 {
                    "FIRST TRACK"
                } else {
                    "LAST TRACK"
                }
                .to_owned(),
            );
            return true;
        }
        let track = &tracks[next];
        let track_id = track.id;
        let track_name = track.name.trim().to_owned();
        self.piano_track.set(track_id);
        self.selected_clip.set(None);
        self.selected_clips.set(Vec::new());
        if self.workspace_screen.get() == "MIXER" {
            self.on_mixer_header_action(
                crate::ameui::shell::draw_mixer::MixerHeaderAction::CenterSelected,
            );
        }
        self.status.set(format!("TRACK {track_name} SELECTED"));
        true
    }

    /// Alt+Left/Right in ARRANGE: nudge the selected clip by one snap
    /// step, clamped at beat 0. Audio regions move through core
    /// `move_region` (one undo entry); unassigned MIDI groups shift
    /// through `reposition_midi_notes` with the same one-step delta.
    fn nudge_selected_clip_keyboard(&self, direction: f32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Clip nudge FAILED".to_owned());
            return;
        };
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return;
        }
        let tracks = self.tracks.get();
        let step = f64::from(self.clipboard_snap_step());
        let signed_step = f64::from(direction) * step;
        let multi = effective.len() > 1;
        let mut plans: Vec<(u32, i32, bool, Option<(u64, u64)>, f64, f64)> = Vec::new();
        let mut locked = 0usize;
        let mut at_start = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.locked {
                locked += 1;
                continue;
            }
            let current = f64::from(clip.start_beat);
            let target = (current + signed_step).max(0.0);
            let delta = target - current;
            if delta.abs() < 1.0e-6 {
                at_start += 1;
                continue;
            }
            plans.push((
                *track_id,
                *clip_id,
                clip.midi,
                clip.midi_onsets,
                target,
                delta,
            ));
        }
        if plans.is_empty() {
            if at_start > 0 {
                self.status.set(
                    if direction < 0.0 {
                        "CLIP AT START"
                    } else {
                        "CLIP NUDGE"
                    }
                    .to_owned(),
                );
            } else if locked > 0 {
                self.set_transport_feedback("Selected clips are locked".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return;
        }
        if multi {
            core.begin_undo_transaction("Nudge Clips");
        }
        let mut moved = 0usize;
        for (track_id, clip_id, midi, onsets, target, delta) in &plans {
            let ok = if *midi {
                if let Some((first, after)) = onsets {
                    core.reposition_midi_notes(*track_id, *first..*after, *delta, false)
                        .is_some()
                } else {
                    false
                }
            } else {
                core.move_region(*track_id, *clip_id as u32, *target)
            };
            if !ok {
                if multi {
                    abort_undo_checked(&core, "Nudge clips", |msg| {
                        self.set_transport_feedback(msg)
                    });
                }
                self.refresh_arrange_state(&core);
                self.set_transport_feedback("CLIP NUDGE FAILED".to_owned());
                return;
            }
            moved += 1;
        }
        if multi {
            let ended =
                end_undo_checked(&core, "Nudge clips", |msg| self.set_transport_feedback(msg));
            self.refresh_arrange_state(&core);
            if ended {
                self.status
                    .set(format!("{moved} CLIPS MOVED {signed_step:+.2} BEATS"));
            }
        } else {
            self.refresh_arrange_state(&core);
            let target = plans[0].4;
            self.status.set(format!("CLIP MOVED TO {target:.2} BEATS"));
        }
    }

    /// Opens the Go to Position modal with an empty draft.
    pub(in crate::ameui) fn open_goto_position_dialog(&self) {
        self.goto_position_text.set(String::new());
        self.goto_position_open.set(true);
        self.status.set("GO TO POSITION".to_owned());
    }

    /// Applies the Go to Position draft and moves the playhead through
    /// Core; reports parse errors on the feedback line.
    fn apply_goto_position(&self) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("Go to position FAILED".to_owned());
            return false;
        };
        let events = core.get_time_signature_events();
        match parse_goto_position(&self.goto_position_text.get(), &events) {
            Ok((beat, label)) => {
                core.set_playhead(core.beats_to_samples(beat));
                self.playhead_beats.set(beat);
                self.goto_position_open.set(false);
                self.status.set(format!("GO TO {label}"));
                self.auto_scroll_playhead(beat);
                true
            }
            Err(message) => {
                self.set_transport_feedback(message.to_owned());
                false
            }
        }
    }

    /// Opens the clip rename overlay for the selected audio clip, with
    /// feedback when nothing / a MIDI range is selected.
    pub(in crate::ameui) fn open_selected_clip_rename_dialog(&self) {
        let Some((track_id, clip_id)) = self.selected_clip.get() else {
            self.set_transport_feedback("No clip selected".to_owned());
            return;
        };
        self.open_clip_rename_dialog(track_id, clip_id);
    }

    /// Opens the clip rename overlay for one audio clip, selecting it
    /// first and seeding the draft with the current region name.
    pub(in crate::ameui) fn open_clip_rename_dialog(&self, track_id: u32, clip_id: i32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let name = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .and_then(|clip| (!clip.midi && clip.id > 0).then(|| clip.name.clone()))
        });
        let Some(name) = name else {
            self.set_transport_feedback("Clip rename supports audio clips".to_owned());
            return;
        };
        self.selected_clips.set(Vec::new());
        self.selected_clip.set(Some((track_id, clip_id)));
        self.piano_track.set(track_id);
        self.clip_rename_track.set(track_id);
        self.clip_rename_clip.set(clip_id);
        self.clip_rename_text.set(name);
        self.status.set("RENAME CLIP".to_owned());
    }

    /// Applies the clip rename draft as one Core region rename, refreshes
    /// the clip mirror and closes the overlay.
    fn apply_clip_rename(&self) {
        let track_id = self.clip_rename_track.get();
        let clip_id = self.clip_rename_clip.get();
        if track_id == 0 || clip_id <= 0 {
            return;
        }
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let name = self.clip_rename_text.get().trim().to_owned();
        if name.is_empty() {
            self.set_transport_feedback("Clip name cannot be empty".to_owned());
            return;
        }
        if name.len() > 128 {
            self.set_transport_feedback("Clip name exceeds 128 bytes".to_owned());
            return;
        }
        if name.contains(' ') {
            self.set_transport_feedback("Clip name contains invalid characters".to_owned());
            return;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Rename clip FAILED".to_owned());
            return;
        };
        if !core.set_region_name(track_id, clip_id as u32, &name) {
            self.set_transport_feedback("Could not rename clip".to_owned());
            return;
        }
        self.refresh_arrange_state(core);
        self.clip_rename_clip.set(0);
        self.clip_rename_track.set(0);
        self.status.set(format!("CLIP RENAMED · {name}"));
    }

    /// Opens the marker rename overlay for the marker sitting at the
    /// playhead (within 0.05 beat), seeding the draft with its current
    /// label. Refuses while the arrangement is locked.
    pub(in crate::ameui) fn open_marker_rename_dialog(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let playhead = f64::from(self.playhead_beats.get());
        let target = self.markers.get().into_iter().min_by(|a, b| {
            (a.beat - playhead)
                .abs()
                .partial_cmp(&(b.beat - playhead).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let Some(marker) = target else {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return;
        };
        if (marker.beat - playhead).abs() > 0.05 {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return;
        }
        self.marker_rename_target.set(marker.id);
        self.marker_rename_text.set(marker.label);
        self.status.set("RENAME MARKER".to_owned());
    }

    /// Applies the marker rename draft as one Core rename, refreshes
    /// the marker mirror and closes the overlay.
    fn apply_marker_rename(&self) {
        let target = self.marker_rename_target.get();
        if target == 0 {
            return;
        }
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let label = self.marker_rename_text.get().trim().to_owned();
        if label.is_empty() {
            self.set_transport_feedback("Marker name cannot be empty".to_owned());
            return;
        }
        if label.len() > 128 {
            self.set_transport_feedback("Marker name exceeds 128 bytes".to_owned());
            return;
        }
        if label.contains('\0') {
            self.set_transport_feedback("Marker name contains invalid characters".to_owned());
            return;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Rename marker FAILED".to_owned());
            return;
        };
        if !core.rename_marker(target, &label) {
            self.set_transport_feedback("Could not rename marker".to_owned());
            return;
        }
        self.markers.set(parse_markers(&core.markers_json()));
        self.marker_rename_target.set(0);
        self.status.set(format!("MARKER RENAMED · {label}"));
    }

    /// Opens the track rename overlay for `track_id`, selecting the
    /// track first (clearing the clip selection so the inspector and
    /// overlay agree on the target) and seeding the draft with the
    /// current name. Refuses while the arrangement is locked.
    pub(in crate::ameui) fn open_track_rename_dialog(&self, track_id: u32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let name = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .map(|track| track.name.clone())
        });
        let Some(name) = name else {
            self.status.set("TRACK NOT FOUND".to_owned());
            return;
        };
        self.selected_clip.set(None);
        self.piano_track.set(track_id);
        self.track_rename_target.set(track_id);
        self.track_rename_text.set(name);
        self.status.set("RENAME TRACK".to_owned());
    }

    /// Applies the rename overlay draft as one Core rename, refreshes
    /// the mirror and closes the overlay. Refuses empty names and
    /// reports failures on the feedback line.
    fn apply_track_rename(&self) {
        let target = self.track_rename_target.get();
        if target == 0 {
            return;
        }
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let name = self.track_rename_text.get().trim().to_owned();
        if name.is_empty() {
            self.set_transport_feedback("Track name cannot be empty".to_owned());
            return;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Rename track FAILED".to_owned());
            return;
        };
        if !core.set_track_name(target, &name) {
            self.set_transport_feedback("Could not rename track".to_owned());
            return;
        }
        self.refresh_arrange_state(core);
        self.track_rename_target.set(0);
        self.status.set(format!("TRACK RENAMED · {name}"));
    }

    /// Alt+Up/Down and Alt+Left/Right on the Mixer page: nudge the
    /// selected track's volume (0..=2) or pan (-1..=1) by 0.05 through
    /// Core, refresh the mirror and report the applied value. Clamps
    /// at the limits and reports instead of failing silently.
    fn adjust_selected_mixer_track(&self, pan_delta: f32, volume_delta: f32) {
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
        let Some(core) = &self.core else {
            return;
        };
        if volume_delta != 0.0 {
            let target = (track.volume + volume_delta).clamp(0.0, 2.0);
            if (target - track.volume).abs() < 1.0e-5 {
                self.status.set(
                    if volume_delta > 0.0 {
                        "VOLUME AT MAXIMUM"
                    } else {
                        "VOLUME AT MINIMUM"
                    }
                    .to_owned(),
                );
                return;
            }
            if core.set_volume(selected, target) {
                self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
                let applied = core.track_volume(selected).unwrap_or(target);
                self.status.set(format!("TRACK VOLUME {applied:.2}"));
            } else {
                self.set_transport_feedback("Could not set track volume".to_owned());
            }
            return;
        }
        if pan_delta != 0.0 {
            let target = (track.pan + pan_delta).clamp(-1.0, 1.0);
            if (target - track.pan).abs() < 1.0e-5 {
                self.status.set(
                    if pan_delta > 0.0 {
                        "PAN AT RIGHT"
                    } else {
                        "PAN AT LEFT"
                    }
                    .to_owned(),
                );
                return;
            }
            if core.set_pan(selected, target) {
                self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
                self.status.set(format!("TRACK PAN {target:+.2}"));
            } else {
                self.set_transport_feedback("Could not set track pan".to_owned());
            }
        }
    }

    /// Fit the arrangement: reset the zoom to 1.0 and scroll to the start.
    fn fit_arrange_zoom_action(&self) {
        self.arrange_zoom.set(1.0);
        self.arrange_scroll_beats.set(0.0);
        self.status.set("FIT ARRANGEMENT".to_owned());
    }

    /// Zoom the arrangement to the selected clip with 50% context around
    /// it, centered horizontally inside the scroll clamp. Reports on the
    /// feedback line when no clip is selected.
    fn zoom_arrange_to_selection_action(&self) -> bool {
        let count = self.effective_selected_clips().len();
        let Some((start, length)) = self
            .selected_clip_bounds()
            .map(|(start, end)| (start, (end - start).max(0.25)))
        else {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        };
        let timeline_end = f64::from(self.timeline_end_beats.get().max(1.0));
        let start = f64::from(start).max(0.0);
        let length = f64::from(length).max(0.25);
        let visible = (length * 1.5).max(1.0).min(timeline_end);
        let zoom = (timeline_end / visible)
            .clamp(f64::from(ARRANGE_ZOOM_MIN), f64::from(ARRANGE_ZOOM_MAX))
            as f32;
        let visible = timeline_end / f64::from(zoom);
        let max_scroll = (timeline_end - visible).max(0.0);
        let centered = start + length * 0.5 - visible * 0.5;
        self.arrange_zoom.set(zoom);
        self.arrange_scroll_beats
            .set(centered.clamp(0.0, max_scroll) as f32);
        if count > 1 {
            self.status
                .set(format!("ZOOM TO {count} CLIPS · {length:.2} BEATS"));
        } else {
            self.status.set(format!("ZOOM TO CLIP · {length:.2} BEATS"));
        }
        true
    }
}
