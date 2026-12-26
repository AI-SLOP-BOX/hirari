

impl HirariAmeApp {

    /// Full note-list replace for keyboard edits, replicating the
    /// underlying core calls of the shared `replace_notes` committer
    /// (`replace_midi_note_contracts` over `notes_to_contracts` in one
    /// undo transaction, then republish from the engine) rather than
    /// calling that helper: its signature is mid-edit elsewhere, and
    /// the keyboard path must not break when it lands differently.
    /// Returns false when the replace is refused (after a checked
    /// abort) or the undo commit fails; feedback mirrors the committer.
    fn keyboard_replace_notes(&self, notes: Vec<PianoNote>) -> bool {
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        };
        let before = self.transport_feedback.get();
        core.begin_undo_transaction("Edit MIDI Notes");
        let applied =
            core.replace_midi_note_contracts(super::notes_to_contracts(&core, &notes), true);
        let ok = if applied {
            end_undo_checked(&core, "MIDI edit", |msg| self.set_transport_feedback(msg))
        } else {
            abort_undo_checked(&core, "MIDI edit", |msg| {
                let current = self.transport_feedback.get();
                self.transport_feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
            false
        };
        republish_notes_from_engine(&core, &self.piano_notes);
        // Round 10 R7: keyboard edits redraw in lockstep with the
        // piano pointer site (`on_piano_pointer`): bump the dirty
        // generation and the piano scene revision together, so the
        // next frame repaints without waiting for the poll snapshot.
        self.dirty_piano.set((
            self.piano_track.get(),
            self.dirty_piano.get().1.wrapping_add(1),
        ));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        if !ok && self.transport_feedback.get() == before {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
        }
        ok
    }

    /// The effective piano selection: Shift extras plus the primary
    /// note, deduped (mirrors the piano DELETE button).
    fn keyboard_effective_selected_notes(&self) -> Vec<usize> {
        let mut indexes = self.selected_notes.get();
        if let Some(primary) = self.selected_note.get() {
            if !indexes.contains(&primary) {
                indexes.push(primary);
            }
        }
        indexes.sort_unstable();
        indexes.dedup();
        indexes
    }

    /// Delete/Backspace in the piano roll: removes the effective
    /// note selection as one undo entry, like the DELETE button.
    fn delete_selected_notes_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let indexes = self.keyboard_effective_selected_notes();
        if indexes.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let mut notes = self.piano_notes.get();
        let mut removed = 0;
        for index in indexes.iter().rev() {
            if *index < notes.len() {
                notes.remove(*index);
                removed += 1;
            }
        }
        if removed == 0 {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        if self.keyboard_replace_notes(notes) {
            self.selected_note.set(None);
            self.selected_notes.set(Vec::new());
            self.status.set(format!("{removed} NOTES DELETED"));
        }
    }

    /// Up/Down in the piano roll: transposes the primary selected
    /// note by `delta` semitones, mirroring the TR-/TR+ buttons
    /// (same track guard and pitch clamp).
    fn transpose_selected_note_keyboard(&self, delta: i32) {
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
            .filter(|index| *index < existing.len())
            .collect();
        let on_track: Vec<usize> = valid
            .iter()
            .copied()
            .filter(|index| existing[*index].track_id == track_id)
            .collect();
        let skipped = valid.len() - on_track.len();
        if on_track.is_empty() {
            let message = if skipped > 0 {
                format!(
                    "No selected note on this track; {skipped} selected on other tracks skipped"
                )
            } else {
                "No note selected".to_owned()
            };
            self.set_transport_feedback(message);
            return;
        }
        let mut notes = existing.clone();
        let mut changed = 0usize;
        let mut expected: Vec<(usize, PianoNote)> = Vec::with_capacity(valid.len());
        for index in &valid {
            let mut want = existing[*index].clone();
            if on_track.contains(index) {
                let next = (i32::from(want.pitch) + delta).clamp(1, 127) as u8;
                if next != want.pitch {
                    notes[*index].pitch = next;
                    want.pitch = next;
                    changed += 1;
                }
            }
            expected.push((*index, want));
        }
        if changed == 0 {
            let mut message = if delta > 0 {
                "NOTE AT TOP OF RANGE".to_owned()
            } else {
                "NOTE AT BOTTOM OF RANGE".to_owned()
            };
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SELECTED ON OTHER TRACKS SKIPPED"));
            }
            self.status.set(message);
            return;
        }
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
            let mut message = if changed == 1 {
                format!("NOTE TRANSPOSED {delta:+}")
            } else {
                format!("{changed} NOTES TRANSPOSED {delta:+}")
            };
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SELECTED ON OTHER TRACKS SKIPPED"));
            }
            self.status.set(message);
        }
    }

    /// Ctrl/Cmd+Alt+Shift+,/. in the MIDI editor: moves every selected note
    /// on the current track to the previous/next pitch that belongs to the
    /// project tonal scale, keeping the selection on the moved notes.
    fn transpose_selected_notes_in_scale_keyboard(&self, direction: i32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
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
            .filter(|index| *index < existing.len())
            .collect();
        let on_track: Vec<usize> = valid
            .iter()
            .copied()
            .filter(|index| existing[*index].track_id == track_id)
            .collect();
        let skipped = valid.len() - on_track.len();
        if on_track.is_empty() {
            let message = if skipped > 0 {
                format!(
                    "No selected note on this track; {skipped} selected on other tracks skipped"
                )
            } else {
                "No note selected".to_owned()
            };
            self.set_transport_feedback(message);
            return false;
        }
        let step_dir = direction.signum();
        let mut notes = existing.clone();
        let mut changed = 0usize;
        let mut at_limit = 0usize;
        let mut expected: Vec<(usize, PianoNote)> = Vec::with_capacity(valid.len());
        for index in &valid {
            let mut want = existing[*index].clone();
            if on_track.contains(index) {
                let mut next = i32::from(want.pitch);
                let mut moved = false;
                for _ in 0..12 {
                    next = (next + step_dir).clamp(0, 127);
                    if core.is_note_in_tonal_scale(next) {
                        moved = true;
                        break;
                    }
                    if next == 0 || next == 127 {
                        break;
                    }
                }
                if moved && next != i32::from(want.pitch) {
                    notes[*index].pitch = next as u8;
                    want.pitch = next as u8;
                    changed += 1;
                } else {
                    at_limit += 1;
                }
            }
            expected.push((*index, want));
        }
        if changed == 0 {
            let mut message = if step_dir > 0 {
                "NOTE AT TOP OF SCALE".to_owned()
            } else {
                "NOTE AT BOTTOM OF SCALE".to_owned()
            };
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SELECTED ON OTHER TRACKS SKIPPED"));
            }
            self.status.set(message);
            return true;
        }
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
            let mut message = if changed == 1 {
                format!(
                    "NOTE SCALE TRANSPOSED {}",
                    if step_dir > 0 { "UP" } else { "DOWN" }
                )
            } else {
                format!(
                    "{changed} NOTES SCALE TRANSPOSED {}",
                    if step_dir > 0 { "UP" } else { "DOWN" }
                )
            };
            if at_limit > 0 {
                message.push_str(&format!(" · {at_limit} AT LIMIT"));
            }
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SELECTED ON OTHER TRACKS SKIPPED"));
            }
            self.status.set(message);
            true
        } else {
            false
        }
    }

    /// Alt+Left/Right in the piano roll: shortens/lengthens every
    /// selected note on the piano track (primary plus Shift extras,
    /// like DELETE/SPLIT) by one snap step (`direction` is the sign),
    /// clamped at the note-contract floor `notes_to_contracts`
    /// applies (`length_beats.max(0.015625)`; the
    /// `PIANO_SPLIT_MIN_BEATS` constant). This is the keyboard
    /// sibling of the right-edge resize drag, whose commit clamps at
    /// one snap step instead of the floor. Selected notes on other
    /// tracks are skipped and reported, never edited silently. Each
    /// press is one undo entry, like a transpose press:
    /// `keyboard_replace_notes` opens a transaction per call. A
    /// shorten press whose every selected note already sits at the
    /// floor refuses without a replace, so it mints no empty undo
    /// entry.
    fn resize_selected_notes_keyboard(&self, direction: f32) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let track_id = self.piano_track.get();
        let existing = self.piano_notes.get();
        let valid: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < existing.len())
            .collect();
        let on_track: Vec<usize> = valid
            .iter()
            .copied()
            .filter(|index| track_id != 0 && existing[*index].track_id == track_id)
            .collect();
        let skipped = valid.len() - on_track.len();
        if on_track.is_empty() {
            let message = if skipped > 0 {
                format!(
                    "No selected note on this track; \
                     {skipped} selected on other tracks skipped"
                )
            } else {
                "No note selected".to_owned()
            };
            self.set_transport_feedback(message);
            return;
        }
        let step = self.clipboard_snap_step();
        let floor = crate::ameui::shell::draw_piano::PIANO_SPLIT_MIN_BEATS;
        let mut notes = existing.clone();
        let mut changed = 0usize;
        let mut at_minimum = 0usize;
        // Expected post-edit values for every valid selected note, in
        // selection order (skipped notes unchanged), so the selection
        // can be relocated by value after the republish — the
        // paste/duplicate precedent — instead of trusting pre-edit
        // indexes into the re-sorted list.
        let mut expected: Vec<PianoNote> = Vec::with_capacity(valid.len());
        for index in &valid {
            let mut expected_note = existing[*index].clone();
            if on_track.contains(index) {
                let old_length = expected_note.length_beats;
                let new_length = (old_length + direction * step).max(floor);
                if direction < 0.0 && new_length <= floor {
                    at_minimum += 1;
                }
                if new_length != old_length {
                    changed += 1;
                    notes[*index].length_beats = new_length;
                    expected_note.length_beats = new_length;
                }
            }
            expected.push(expected_note);
        }
        if changed == 0 {
            let message = if skipped > 0 {
                format!(
                    "Note length at minimum; \
                     {skipped} selected on other tracks skipped"
                )
            } else {
                "Note length at minimum".to_owned()
            };
            self.set_transport_feedback(message);
            return;
        }
        let primary_before = self.selected_note.get();
        if self.keyboard_replace_notes(notes) {
            let republished = self.piano_notes.get();
            let mut claimed = vec![false; republished.len()];
            let mut found: Vec<Option<usize>> = Vec::with_capacity(expected.len());
            for expected_note in &expected {
                let hit = republished.iter().enumerate().find(|(index, note)| {
                    !claimed[*index]
                        && note.track_id == expected_note.track_id
                        && note.pitch == expected_note.pitch
                        && note.velocity == expected_note.velocity
                        && note.articulation == expected_note.articulation
                        && (note.start_beat - expected_note.start_beat).abs() < 0.01
                        && (note.length_beats - expected_note.length_beats).abs() < 0.01
                });
                if let Some((index, _)) = hit {
                    claimed[index] = true;
                    found.push(Some(index));
                } else {
                    found.push(None);
                }
            }
            let located: Vec<usize> = found.iter().flatten().copied().collect();
            if !located.is_empty() {
                let new_primary = primary_before
                    .and_then(|primary| valid.iter().position(|index| *index == primary))
                    .and_then(|position| found[position])
                    .or_else(|| located.first().copied());
                self.selected_note.set(new_primary);
                let mut extras = located;
                extras.sort_unstable();
                extras.dedup();
                self.selected_notes.set(extras);
            }
            let mut status = if direction < 0.0 && changed == 1 && at_minimum == 1 {
                format!("NOTE LENGTH AT MINIMUM {floor} BEATS")
            } else {
                let verb = if direction > 0.0 {
                    "LENGTHENED"
                } else {
                    "SHORTENED"
                };
                let noun = if changed == 1 { "NOTE" } else { "NOTES" };
                format!("{changed} {noun} {verb} BY {step} BEATS")
            };
            if at_minimum > 0 && !(direction < 0.0 && changed == 1 && at_minimum == 1) {
                status.push_str(&format!("; {at_minimum} AT MINIMUM LENGTH"));
            }
            if skipped > 0 {
                status.push_str(&format!("; {skipped} SELECTED ON OTHER TRACKS SKIPPED"));
            }
            self.status.set(status);
        }
    }

    /// Delete in automation mode: removes the selected automation
    /// points (primary plus Shift-marquee extras, via
    /// `effective_auto_points`) from the active lane in one undo
    /// transaction (mirrors the toolbar DEL PT button over the direct
    /// core automation calls). The selection is cleared after the
    /// transaction attempt, on failure too — exactly the toolbar's
    /// clear-on-attempt semantics; the early refusals above that
    /// attempt (locked, no engine, empty/out-of-range selection)
    /// leave it intact, also as on the toolbar.
    fn delete_selected_auto_point_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Automation edit FAILED".to_owned());
            return;
        };
        let effective = effective_auto_points(self.auto_point.get(), &self.auto_points.get());
        if effective.is_empty() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return;
        }
        let tracks = self.tracks.get();
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.set_transport_feedback("No automation point selected".to_owned());
            return;
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
            0 => track.volume_automation.clone(),
            1 => track.pan_automation.clone(),
            lane_index => {
                let Some(plugin_lane_data) = track.plugin_automation.get((lane_index - 2) as usize)
                else {
                    self.set_transport_feedback("No automation point selected".to_owned());
                    return;
                };
                plugin_lane = Some((plugin_lane_data.plugin_index, plugin_lane_data.parameter_id));
                plugin_lane_data.points.clone()
            }
        };
        let before_len = points.len();
        let points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = points
            .into_iter()
            .enumerate()
            .filter(|(point_index, _)| !effective.contains(point_index))
            .map(|(_, point)| point)
            .collect();
        if points.len() == before_len {
            self.set_transport_feedback("No automation point selected".to_owned());
            return;
        }
        // Round-13 F1 third path: pack through the shared curve-preserving
        // packer (identical to the toolbar DEL PT call), never flat 0.0.
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Edit Automation");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let _ended = end_undo_checked(&core, "Automation edit", |msg| {
                self.set_transport_feedback(msg)
            });
            self.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
            self.status.set("AUTOMATION POINT DELETED".to_owned());
        } else {
            abort_undo_checked(&core, "Automation edit", |msg| {
                let current = self.transport_feedback.get();
                self.transport_feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
        }
        // Cleared after the transaction attempt, success or failure
        // alike (toolbar DEL PT parity); the extras go with the
        // primary so no stale index survives the shift.
        self.auto_point.set(None);
        self.auto_points.set(Vec::new());
    }

    /// Ctrl+D in the arrangement: duplicates the primary selected
    /// clip right after itself (the canvas duplicate tool's core
    /// paths: `duplicate_midi_clip` for MIDI groups,
    /// `duplicate_region` for audio regions).
    /// Edit-menu Select All: the same selection as Ctrl/Cmd+A, shared
    /// by the menu and palette dispatch. Returns false off ARRANGE/MIDI.
    /// Ctrl/Cmd+Shift+I / Edit menu: inverts the effective selection in
    /// the active workspace (clips in ARRANGE, automation points in AUTO,
    /// notes in MIDI), selecting the remaining items and clearing when
    /// everything was already selected.
    fn invert_selection_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            let count = self.piano_notes.get().len();
            let effective: Vec<usize> = self
                .keyboard_effective_selected_notes()
                .into_iter()
                .filter(|index| *index < count)
                .collect();
            let inverted: Vec<usize> = (0..count)
                .filter(|index| !effective.contains(index))
                .collect();
            let selected_count = inverted.len();
            if let Some(primary) = inverted.first().copied() {
                self.selected_note.set(Some(primary));
                self.selected_notes
                    .set(inverted.into_iter().skip(1).collect());
            } else {
                self.selected_note.set(None);
                self.selected_notes.set(Vec::new());
            }
            self.status
                .set(format!("{selected_count} NOTES SELECTION INVERTED"));
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                let track_id = self.auto_track.get();
                let lane = self.auto_lane.get();
                let points_len = self
                    .tracks
                    .get()
                    .iter()
                    .find(|track| track.id == track_id)
                    .map(|track| match lane {
                        0 => track.volume_automation.len(),
                        1 => track.pan_automation.len(),
                        lane_index => track
                            .plugin_automation
                            .get((lane_index - 2) as usize)
                            .map(|lane_data| lane_data.points.len())
                            .unwrap_or(0),
                    })
                    .unwrap_or(0);
                if points_len == 0 {
                    self.auto_point.set(None);
                    self.auto_points.set(Vec::new());
                    self.status.set("NO AUTOMATION POINTS".to_owned());
                    return true;
                }
                let effective =
                    effective_auto_points(self.auto_point.get(), &self.auto_points.get());
                let inverted: Vec<usize> = (0..points_len)
                    .filter(|index| !effective.contains(index))
                    .collect();
                let selected_count = inverted.len();
                if let Some(primary) = inverted.first().copied() {
                    self.auto_point.set(Some(primary));
                    self.auto_points.set(inverted.into_iter().skip(1).collect());
                } else {
                    self.auto_point.set(None);
                    self.auto_points.set(Vec::new());
                }
                self.status.set(format!(
                    "{selected_count} AUTOMATION POINTS SELECTION INVERTED"
                ));
                return true;
            }
            let all: Vec<(u32, i32)> = self
                .tracks
                .get()
                .iter()
                .flat_map(|track| track.clips.iter().map(|clip| (track.id, clip.id)))
                .collect();
            let effective = self.effective_selected_clips();
            let inverted: Vec<(u32, i32)> = all
                .into_iter()
                .filter(|pair| !effective.contains(pair))
                .collect();
            let selected_count = inverted.len();
            if let Some(primary) = inverted.first().copied() {
                self.selected_clip.set(Some(primary));
                self.selected_clips
                    .set(inverted.into_iter().skip(1).collect());
            } else {
                self.selected_clip.set(None);
                self.selected_clips.set(Vec::new());
            }
            self.status
                .set(format!("{selected_count} CLIPS SELECTION INVERTED"));
            return true;
        }
        false
    }

    fn edit_select_all_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            let count = self.piano_notes.get().len();
            self.selected_notes.set((0..count).collect());
            self.status.set(format!("{count} NOTES SELECTED"));
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                return self.select_all_auto_points_keyboard();
            }
            let tracks = self.tracks.get();
            let all: Vec<(u32, i32)> = tracks
                .iter()
                .flat_map(|track| track.clips.iter().map(|clip| (track.id, clip.id)))
                .collect();
            let count = all.len();
            self.selected_clips.set(all);
            self.status.set(format!("{count} CLIPS SELECTED"));
            return true;
        }
        false
    }

    /// Edit-menu Duplicate: Ctrl/Cmd+D's target (selected notes in the
    /// piano roll, the selected clip in ARRANGE outside AUTO).
    fn edit_duplicate_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            self.duplicate_selected_notes_keyboard();
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" && !self.auto_mode.get() {
            self.duplicate_selected_clip_keyboard();
            return true;
        }
        false
    }

    /// Edit-menu Delete: notes in MIDI, the selected automation point
    /// in AUTO, or the effective clip selection under the edit lock.
    fn edit_delete_action(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            self.delete_selected_notes_keyboard();
            return true;
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                self.delete_selected_auto_point_keyboard();
                return true;
            }
            if self.can_delete_arrange_clip() {
                self.delete_arrange_clip();
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        false
    }
}
