

impl HirariAmeApp {


    fn edit_copy_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            self.copy_selected_notes_keyboard();
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                return self.copy_selected_auto_points_keyboard();
            }
            self.copy_selected_clip_keyboard();
            return true;
        }
        false
    }

    fn edit_cut_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            self.cut_selected_notes_keyboard();
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                return self.cut_selected_auto_points_keyboard();
            }
            self.cut_selected_clip_keyboard();
            return true;
        }
        false
    }

    fn edit_paste_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            self.paste_notes_clipboard_keyboard();
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                return self.paste_auto_points_keyboard();
            }
            self.paste_clip_clipboard_keyboard();
            return true;
        }
        false
    }

    /// Upgrade 883: shared selected-track mute/solo toggle behind the M/S
    /// keys and the Track menu's Mute/Solo Selected Track items.
    fn toggle_selected_track_flag(&self, solo: bool) {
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
        let next = if solo { !track.solo } else { !track.muted };
        if solo {
            core.set_solo(selected, next);
        } else {
            core.set_mute(selected, next);
        }
        self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
        self.status.set(format!(
            "{} {}",
            if solo { "SOLO" } else { "MUTE" },
            if next { "ON" } else { "OFF" }
        ));
    }

    /// Alt+Shift+S in ARRANGE/MIXER and the Track menu: toggles solo
    /// exclusively on the selected track (clearing solos on every other
    /// track); pressing again on the already exclusive track clears it.
    fn toggle_solo_exclusive_keyboard(&self) -> bool {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return true;
        }
        let Some(core) = &self.core else {
            return false;
        };
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == selected) else {
            self.status.set("No track selected".to_owned());
            return true;
        };
        let name = track.name.trim().to_owned();
        let others: Vec<u32> = tracks
            .iter()
            .filter(|candidate| candidate.id != selected && candidate.solo)
            .map(|candidate| candidate.id)
            .collect();
        if track.solo && others.is_empty() {
            core.set_solo(selected, false);
            self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
            self.status.set(format!("SOLO EXCLUSIVE OFF · {name}"));
        } else {
            for other in others {
                core.set_solo(other, false);
            }
            core.set_solo(selected, true);
            self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
            self.status.set(format!("SOLO EXCLUSIVE ON · {name}"));
        }
        true
    }

    /// Alt+Shift+F in ARRANGE/MIDI and the Track menu: toggles the chord
    /// track follow opt-in on the selected track.
    fn toggle_selected_track_chord_follow_keyboard(&self) -> bool {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return true;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Follow chord track FAILED".to_owned());
            return false;
        };
        let next = !core.track_chord_follow(selected);
        if core.set_track_chord_follow(selected, next) {
            let message = if next {
                "CHORD FOLLOW ON"
            } else {
                "CHORD FOLLOW OFF"
            }
            .to_owned();
            self.status.set(message.clone());
            self.transport_feedback.set(Some(message));
            self.dirty_layout
                .set(self.dirty_layout.get().wrapping_add(1));
            true
        } else {
            self.set_transport_feedback("Follow chord track FAILED".to_owned());
            false
        }
    }

    /// Alt+Shift+A in ARRANGE/MIDI and the Track menu: snaps the selected
    /// track's written notes onto the active chord track (one undo step)
    /// once chord follow is enabled.
    fn apply_selected_track_chord_follow_keyboard(&self) -> bool {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return true;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Apply chord follow FAILED".to_owned());
            return false;
        };
        if !core.track_chord_follow(selected) {
            self.set_transport_feedback("Enable FOLLOW CHORDS first".to_owned());
            return false;
        }
        if core.apply_chord_follow_to_track(selected) {
            self.refresh_arrange_state(core);
            self.dirty_piano
                .set((selected, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
            self.dirty_layout
                .set(self.dirty_layout.get().wrapping_add(1));
            self.status.set("CHORD FOLLOW APPLIED".to_owned());
            self.transport_feedback
                .set(Some("CHORD FOLLOW APPLIED".to_owned()));
            true
        } else {
            self.set_transport_feedback("Apply chord follow FAILED".to_owned());
            false
        }
    }

    /// Edit menu: selects every note on the current MIDI track that is in
    /// (or out of) the project tonal scale.
    fn select_notes_by_scale_keyboard(&self, in_scale: bool) -> bool {
        let Some(core) = &self.core else {
            self.status.set("NO SCALE".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.status.set("NO NOTES".to_owned());
            return false;
        }
        let selected: Vec<usize> = self
            .piano_notes
            .get()
            .iter()
            .enumerate()
            .filter(|(_, note)| {
                note.track_id == track_id
                    && core.is_note_in_tonal_scale(i32::from(note.pitch)) == in_scale
            })
            .map(|(index, _)| index)
            .collect();
        let count = selected.len();
        if count == 0 {
            self.selected_note.set(None);
            self.selected_notes.set(Vec::new());
            self.status.set(
                if in_scale {
                    "NO NOTES IN SCALE"
                } else {
                    "ALL NOTES IN SCALE"
                }
                .to_owned(),
            );
            return true;
        }
        self.selected_note.set(selected.first().copied());
        self.selected_notes
            .set(selected.into_iter().skip(1).collect());
        self.status.set(format!(
            "{count} NOTES {} SCALE SELECTED",
            if in_scale { "IN" } else { "OUT OF" }
        ));
        true
    }

    /// Edit menu: applies chord follow only to the selected notes' time
    /// span through the core range API (one undo step), refusing until the
    /// track has chord follow enabled.
    fn apply_chord_follow_to_selection_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Apply chord follow FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        if !core.track_chord_follow(track_id) {
            self.set_transport_feedback("Enable FOLLOW CHORDS first".to_owned());
            return false;
        }
        let notes = self.piano_notes.get();
        let mut bounds: Option<(f32, f32)> = None;
        for index in self.keyboard_effective_selected_notes() {
            let Some(note) = notes.get(index) else {
                continue;
            };
            if note.track_id != track_id {
                continue;
            }
            let start = note.start_beat;
            let end = note.start_beat + note.length_beats.max(0.0);
            bounds = Some(match bounds {
                Some((lo, hi)) => (lo.min(start), hi.max(end)),
                None => (start, end),
            });
        }
        let Some((start, end)) = bounds else {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        };
        let start_sample = core.beats_to_samples(f64::from(start.max(0.0)));
        let end_sample = core.beats_to_samples(f64::from(end.max(0.0)));
        if end_sample <= start_sample {
            self.set_transport_feedback("No note selection range".to_owned());
            return false;
        }
        if core.apply_chord_follow_to_midi_range(track_id, start_sample, end_sample) {
            self.refresh_arrange_state(core);
            self.dirty_piano
                .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
            self.dirty_layout
                .set(self.dirty_layout.get().wrapping_add(1));
            self.status
                .set("CHORD FOLLOW APPLIED TO SELECTION".to_owned());
            self.transport_feedback
                .set(Some("CHORD FOLLOW APPLIED TO SELECTION".to_owned()));
            true
        } else {
            self.set_transport_feedback("Apply chord follow FAILED".to_owned());
            false
        }
    }

    /// Alt+Shift+,/. in ARRANGE/MIDI and Edit menu: steps the chord root
    /// picked for ADD CHORD down/up by one semitone.
    fn step_chord_root_keyboard(&self, delta: i32) -> bool {
        let root = self.chord_root.get();
        let next = if delta < 0 {
            root.saturating_sub(1)
        } else {
            (root + 1).min(127)
        };
        self.chord_root.set(next);
        const ROOT_NAMES: [&str; 12] = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        let message = format!(
            "CHORD ROOT {} {}",
            ROOT_NAMES[(next % 12) as usize],
            i32::try_from(next / 12).unwrap_or(0) - 1
        );
        self.status.set(message.clone());
        self.transport_feedback.set(Some(message));
        true
    }

    /// Alt+Shift+Q in ARRANGE/MIDI and Edit menu: cycles the chord
    /// quality picked for ADD CHORD (maj -> min -> 7 -> sus4).
    fn cycle_chord_quality_keyboard(&self) -> bool {
        let next = (self.chord_quality.get() + 1) % 4;
        self.chord_quality.set(next);
        let label = match next {
            1 => "MIN",
            2 => "7TH",
            3 => "SUS4",
            _ => "MAJ",
        };
        let message = format!("CHORD QUALITY {label}");
        self.status.set(message.clone());
        self.transport_feedback.set(Some(message));
        true
    }

    /// Alt+Shift+C in ARRANGE/MIDI and Edit menu: upserts the chord picked
    /// by chord_root / chord_quality at the snapped playhead tick.
    fn add_chord_at_playhead_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Add chord at playhead FAILED".to_owned());
            return false;
        };
        let root = self.chord_root.get().min(127);
        let quality = self.chord_quality.get();
        if quality > 3 {
            return false;
        }
        let beat = self.clipboard_snapped_playhead();
        let tick = (beat * 960.0).round() as u64;
        const ROOT_NAMES: [&str; 12] = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        let (intervals, suffix): (&[u8], &str) = match quality {
            1 => (&[0, 3, 7], "m"),
            2 => (&[0, 4, 7, 10], "7"),
            3 => (&[0, 5, 7], "sus4"),
            _ => (&[0, 4, 7], ""),
        };
        let name = format!("{}{suffix}", ROOT_NAMES[(root % 12) as usize]);
        if core.upsert_chord_event(tick, root as u8, intervals.to_vec(), &name) {
            let message = format!("CHORD {name} @ {beat:.1}");
            self.status.set(message.clone());
            self.transport_feedback.set(Some(message));
            self.dirty_layout
                .set(self.dirty_layout.get().wrapping_add(1));
            true
        } else {
            self.set_transport_feedback("Add chord at playhead FAILED".to_owned());
            false
        }
    }

    /// Alt+Shift+Backspace in ARRANGE/MIDI and Edit menu: clears every
    /// chord-track event (one undoable history entry).
    fn clear_chord_track_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Clear chord lane FAILED".to_owned());
            return false;
        };
        let was_empty = serde_json::from_str::<Vec<serde_json::Value>>(&core.chord_track_json())
            .map(|events| events.is_empty())
            .unwrap_or(false);
        if was_empty {
            self.status.set("CHORD TRACK ALREADY EMPTY".to_owned());
            return true;
        }
        let removed = core.clear_chord_track();
        if removed > 0 {
            let message = format!("CHORD TRACK CLEARED · {removed} EVENT(S)");
            self.status.set(message.clone());
            self.transport_feedback.set(Some(message));
            self.dirty_layout
                .set(self.dirty_layout.get().wrapping_add(1));
            true
        } else {
            self.status.set("CHORD TRACK ALREADY EMPTY".to_owned());
            true
        }
    }

    /// Alt+Shift+Delete in ARRANGE/MIDI and Edit menu: removes the chord
    /// event at the playhead (raw tick first, then snapped tick) as one
    /// chord-history entry.
    fn delete_chord_at_playhead_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Delete chord FAILED".to_owned());
            return false;
        };
        let raw_beat = self.playhead_beats.get().max(0.0);
        let snapped_beat = self.clipboard_snapped_playhead();
        for beat in [raw_beat, snapped_beat] {
            let tick = (beat * 960.0).round() as u64;
            if core.remove_chord_events_range(tick, tick) > 0 {
                let message = format!("CHORD REMOVED @ {beat:.1}");
                self.status.set(message.clone());
                self.transport_feedback.set(Some(message));
                self.dirty_layout
                    .set(self.dirty_layout.get().wrapping_add(1));
                return true;
            }
        }
        self.status.set("NO CHORD AT PLAYHEAD".to_owned());
        true
    }

    /// Alt+Shift+X in ARRANGE and Edit menu: sets matching crossfade fades
    /// on every overlapping pair of selected unlocked audio clips on the
    /// same track (overlap / clip length, clamped 0..1) in one undo step.
    fn auto_crossfade_selected_clips_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.len() < 2 {
            self.set_transport_feedback("Select at least two clips".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut grouped: std::collections::HashMap<u32, Vec<(i32, f32, f32, f32, f32)>> =
            std::collections::HashMap::new();
        let mut skipped = 0usize;
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            if clip.midi || clip.id <= 0 || clip.locked || clip.length_beats <= 0.0 {
                skipped += 1;
                continue;
            }
            grouped.entry(*track_id).or_default().push((
                clip.id,
                clip.start_beat,
                clip.length_beats,
                clip.fade_in,
                clip.fade_out,
            ));
        }
        let mut fades: std::collections::HashMap<(u32, i32), (f32, f32)> =
            std::collections::HashMap::new();
        let mut original: std::collections::HashMap<(u32, i32), (f32, f32)> =
            std::collections::HashMap::new();
        for (track_id, clips) in &grouped {
            for &(clip_id, _, _, fade_in, fade_out) in clips {
                original.insert((*track_id, clip_id), (fade_in, fade_out));
                fades.insert((*track_id, clip_id), (fade_in, fade_out));
            }
        }
        let mut overlaps = 0usize;
        for (track_id, clips) in &mut grouped {
            clips.sort_by(|left, right| {
                left.1
                    .total_cmp(&right.1)
                    .then_with(|| left.0.cmp(&right.0))
            });
            for i in 0..clips.len() {
                for j in (i + 1)..clips.len() {
                    let (id_a, start_a, len_a, _, _) = clips[i];
                    let (id_b, start_b, len_b, _, _) = clips[j];
                    let end_a = start_a + len_a;
                    let end_b = start_b + len_b;
                    let overlap = end_a.min(end_b) - start_a.max(start_b);
                    if overlap <= 1.0e-4 {
                        continue;
                    }
                    overlaps += 1;
                    let fade_out_a = (overlap / len_a).clamp(0.0, 1.0);
                    let fade_in_b = (overlap / len_b).clamp(0.0, 1.0);
                    if let Some(entry) = fades.get_mut(&(*track_id, id_a)) {
                        entry.1 = entry.1.max(fade_out_a);
                    }
                    if let Some(entry) = fades.get_mut(&(*track_id, id_b)) {
                        entry.0 = entry.0.max(fade_in_b);
                    }
                }
            }
        }
        if overlaps == 0 {
            if skipped > 0 && grouped.values().all(Vec::is_empty) {
                self.set_transport_feedback("Clip crossfade supports audio clips".to_owned());
            } else {
                self.status.set("NO OVERLAPPING SELECTED CLIPS".to_owned());
            }
            return true;
        }
        let plans: Vec<(u32, u32, f32, f32)> = fades
            .iter()
            .filter_map(|(key, &(fade_in, fade_out))| {
                let &(old_in, old_out) = original.get(key)?;
                if (fade_in - old_in).abs() < 1.0e-4 && (fade_out - old_out).abs() < 1.0e-4 {
                    None
                } else {
                    Some((key.0, key.1 as u32, fade_in, fade_out))
                }
            })
            .collect();
        if plans.is_empty() {
            self.status.set("CLIPS ALREADY CROSSFADED".to_owned());
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Auto-Crossfade Clips");
        for (track_id, clip_id, fade_in, fade_out) in &plans {
            if !core.set_region_fades(*track_id, *clip_id, *fade_in, *fade_out) {
                abort_undo_checked(core, "Auto-crossfade clips", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP CROSSFADE REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Auto-crossfade clips", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            let mut message = if overlaps == 1 {
                "CLIP CROSSFADE SET · 1 OVERLAP".to_owned()
            } else {
                format!("{overlaps} OVERLAPS CROSSFADED · {} CLIPS", plans.len())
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

    /// Ctrl/Cmd+Alt+Shift+Home in ARRANGE and Edit menu: resets the warp
    /// ratio of every selected unlocked audio clip to 1.00x in one undo.
    fn reset_selected_clip_warp_keyboard(&self) -> bool {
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
            if clip.midi || clip.id <= 0 || clip.locked {
                skipped += 1;
                continue;
            }
            if (clip.warp_ratio - 1.0).abs() < 1.0e-4 {
                already += 1;
                continue;
            }
            plans.push((*track_id, clip.id as u32));
        }
        if plans.is_empty() {
            if already > 0 {
                self.status.set(if already == 1 && effective.len() == 1 {
                    "CLIP WARP ALREADY 1.00x".to_owned()
                } else {
                    format!("{already} CLIPS WARP ALREADY 1.00x")
                });
            } else if skipped > 0 {
                self.set_transport_feedback("Clip warp supports audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Reset Clip Warp");
        for (track_id, clip_id) in &plans {
            if !core.set_region_warp_ratio(*track_id, *clip_id, 1.0) {
                abort_undo_checked(core, "Reset clip warp", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP WARP RESET REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Reset clip warp", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            let mut message = if plans.len() == 1 && effective.len() == 1 {
                "CLIP WARP RESET".to_owned()
            } else {
                format!("{} CLIPS WARP RESET", plans.len())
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

    /// Track-menu / context-menu Paste Strip Settings to All Other
    /// Tracks: every mirrored track except the clipboard source, with
    /// the helper naming the empty-clipboard / no-other-tracks cases.
    fn paste_strip_settings_to_all_other_tracks(&self) {
        let source = self
            .strip_settings_clipboard
            .get()
            .map(|snapshot| snapshot.source_track_id);
        let targets: Vec<u32> = self.tracks.with(|tracks| {
            tracks
                .iter()
                .map(|track| track.id)
                .filter(|id| Some(*id) != source)
                .collect()
        });
        self.paste_ctx_track_strip_settings(&targets);
    }

    /// Shift+S / palette CYCLE SNAP: advances the snap division through
    /// the straight and triplet grids in increasing resolution
    /// (1/1, 1/2, 1/4, 1/4T, 1/8, 1/8T, 1/16, 1/16T, 1/32, 1/32T) and
    /// wraps back to 1/1, reporting the new division on the status line.
    fn cycle_snap_division_action(&self) {
        let current = self.arrange_snap_division.get();
        let next = SNAP_DIVISIONS
            .iter()
            .find(|division| **division > current + 1.0e-4)
            .copied()
            .unwrap_or(SNAP_DIVISIONS[0]);
        self.arrange_snap_division.set(next);
        self.dirty_layout
            .set(self.dirty_layout.get().wrapping_add(1));
        self.status
            .set(format!("SNAP {}", snap_division_label(next as u32)));
    }

    /// Zoom to Cycle (Ctrl+Alt+Z / Arrange menu): fits the cycle range
    /// with 50% context and centers it, mirroring zoom-to-selection.
    fn zoom_arrange_to_cycle_action(&self) -> bool {
        let start = f64::from(self.cycle_start_beats.get());
        let end = f64::from(self.cycle_end_beats.get());
        if !(start.is_finite() && end.is_finite()) || end <= start + 1.0e-4 {
            self.set_transport_feedback("No cycle range".to_owned());
            return false;
        }
        let timeline_end = f64::from(self.timeline_end_beats.get().max(1.0));
        let length = end - start;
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
        self.status
            .set(format!("ZOOM TO CYCLE · {length:.2} BEATS"));
        true
    }

    /// Toggles arrangement grid visibility and reports the state (G /
    /// View menu).
    fn toggle_arrange_grid_action(&self) -> bool {
        let next = !self.arrange_grid_visible.get();
        self.arrange_grid_visible.set(next);
        self.dirty_layout
            .set(self.dirty_layout.get().wrapping_add(1));
        self.status
            .set(if next { "GRID ON" } else { "GRID OFF" }.to_owned());
        next
    }

    /// Toggles playhead auto-scroll and reports the state (F in ARRANGE /
    /// View menu).
    fn toggle_arrange_auto_scroll_action(&self) -> bool {
        let next = !self.arrange_auto_scroll.get();
        self.arrange_auto_scroll.set(next);
        self.status.set(
            if next {
                "AUTO-SCROLL ON"
            } else {
                "AUTO-SCROLL OFF"
            }
            .to_owned(),
        );
        next
    }
}
