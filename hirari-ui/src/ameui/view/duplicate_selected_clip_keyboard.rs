

impl HirariAmeApp {


    fn duplicate_selected_clip_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Duplicate clip FAILED".to_owned());
            return;
        };
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return;
        }
        if effective.len() > 1 {
            let tracks = self.tracks.get();
            let step = 4.0 / f64::from(self.arrange_snap_division.get().max(1.0));
            let mut plans: Vec<(u32, u32, f64)> = Vec::new();
            let mut skipped_locked = 0usize;
            let mut skipped_midi = 0usize;
            for (track_id, clip_id) in &effective {
                let Some(clip) = tracks
                    .iter()
                    .find(|track| track.id == *track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                else {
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
                let end = f64::from(clip.start_beat + clip.length_beats);
                let target = (end / step).ceil() * step;
                plans.push((*track_id, clip.id as u32, target));
            }
            if plans.is_empty() {
                self.set_transport_feedback(
                    if skipped_locked > 0 {
                        "Selected clips are locked"
                    } else {
                        "Duplicate selection supports audio clips"
                    }
                    .to_owned(),
                );
                return;
            }
            core.begin_undo_transaction("Duplicate Clips");
            let mut created: Vec<(u32, i32)> = Vec::new();
            for (track_id, clip_id, target) in &plans {
                let new_id = core.duplicate_region(*track_id, *clip_id, *target);
                if new_id == 0 {
                    abort_undo_checked(&core, "Duplicate clips", |msg| {
                        self.set_transport_feedback(msg)
                    });
                    self.refresh_arrange_state(&core);
                    self.set_transport_feedback("CLIP DUPLICATE FAILED".to_owned());
                    return;
                }
                created.push((*track_id, new_id as i32));
            }
            let ended = end_undo_checked(&core, "Duplicate clips", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(&core);
            if ended {
                self.selected_clip.set(created.first().copied());
                self.selected_clips
                    .set(created.iter().skip(1).copied().collect());
                self.selected_midi_onsets.set(None);
                let mut message = format!("{} CLIPS DUPLICATED", created.len());
                if skipped_locked + skipped_midi > 0 {
                    message.push_str(&format!(" · {} SKIPPED", skipped_locked + skipped_midi));
                }
                self.status.set(message);
            }
            return;
        }
        let (track_id, clip_id) = effective[0];
        let tracks = self.tracks.get();
        let Some(clip) = tracks
            .iter()
            .find(|track| track.id == track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
            .cloned()
        else {
            self.set_transport_feedback("Could not duplicate the selected clip".to_owned());
            return;
        };
        if clip.locked {
            self.set_transport_feedback("Selected clip is locked".to_owned());
            return;
        }
        if clip.midi {
            if clip.midi_onsets.is_none() {
                self.set_transport_feedback("Could not duplicate the selected clip".to_owned());
                return;
            }
            self.duplicate_midi_clip(&core, &tracks, track_id, clip_id);
            return;
        }
        let step = 4.0 / f64::from(self.arrange_snap_division.get().max(1.0));
        let end = f64::from(clip.start_beat + clip.length_beats);
        let target = (end / step).ceil() * step;
        let new_id = core.duplicate_region(track_id, clip_id as u32, target);
        if engine_checked(new_id != 0, "Duplicate clip", |msg| {
            self.set_transport_feedback(msg)
        }) {
            self.selected_clip.set(Some((track_id, new_id as i32)));
            self.status.set("CLIP DUPLICATED".to_owned());
            self.refresh_arrange_state(&core);
        }
    }

    /// Snap step in beats for the current snap division (4 beats per
    /// bar; the duplicate helpers derive their targets the same way).
    fn clipboard_snap_step(&self) -> f32 {
        4.0 / self.arrange_snap_division.get().max(1.0)
    }

    /// Playhead snapped to the current snap division, for clipboard
    /// pastes (notes and clips alike).
    fn clipboard_snapped_playhead(&self) -> f64 {
        f64::from(snap_beats(
            self.playhead_beats.get().max(0.0) as f32,
            self.clipboard_snap_step(),
        ))
    }

    /// Ctrl+C in the piano roll: copies the effective note selection
    /// (extras plus primary, like DELETE) with beats relative to the
    /// selection's earliest start. Read-only, so the edit lock does not
    /// gate it.
    fn copy_selected_notes_keyboard(&self) -> bool {
        let notes = self.piano_notes.get();
        let indexes: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < notes.len())
            .collect();
        if indexes.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let min_start = indexes
            .iter()
            .map(|index| notes[*index].start_beat)
            .fold(f32::INFINITY, f32::min);
        let count = indexes.len();
        let copied = indexes
            .iter()
            .map(|index| {
                let mut note = notes[*index].clone();
                note.start_beat = (note.start_beat - min_start).max(0.0);
                note
            })
            .collect();
        self.piano_notes_clipboard.set(copied);
        self.piano_notes_clipboard_origin.set(min_start);
        self.status.set(format!("{count} NOTES COPIED"));
        true
    }

    /// Ctrl+X in the piano roll: copy, then delete the selection
    /// through `keyboard_replace_notes` as one undo entry. The lock
    /// blocks the cut as a whole (no clipboard overwrite).
    fn cut_selected_notes_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        if !self.copy_selected_notes_keyboard() {
            return;
        }
        let mut notes = self.piano_notes.get();
        let mut removed = 0;
        for index in self.keyboard_effective_selected_notes().iter().rev() {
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
            self.status.set(format!("{removed} NOTES CUT"));
        }
    }

    /// Ctrl+V in the piano roll: pastes the clipboard notes at the
    /// snapped playhead through , then selects
    /// the pasted notes (primary = first pasted index).
    fn paste_notes_clipboard_keyboard(&self) {
        let origin = self.clipboard_snapped_playhead() as f32;
        let _ = self.paste_notes_clipboard_at_origin_keyboard(origin, "NOTES PASTED");
    }

    /// Ctrl+Shift+V in the MIDI editor / Edit menu: pastes the clipboard
    /// notes back at the earliest start beat captured when they were
    /// copied, selecting the pasted notes.
    fn paste_notes_at_original_keyboard(&self) -> bool {
        let origin = self.piano_notes_clipboard_origin.get();
        self.paste_notes_clipboard_at_origin_keyboard(origin, "NOTES PASTED AT ORIGINAL POSITION")
    }

    fn paste_notes_clipboard_at_origin_keyboard(&self, origin: f32, suffix: &str) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let clipboard = self.piano_notes_clipboard.get();
        if clipboard.is_empty() {
            self.set_transport_feedback("Clipboard empty".to_owned());
            return false;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        }
        let pasted: Vec<PianoNote> = clipboard
            .iter()
            .map(|note| {
                let mut pasted = note.clone();
                pasted.start_beat = origin + note.start_beat;
                pasted
            })
            .collect();
        let count = pasted.len();
        let mut notes = self.piano_notes.get();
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
            if !found.is_empty() {
                self.selected_note.set(found.first().copied());
                self.selected_notes.set(found);
            }
            self.status.set(format!("{count} {suffix}"));
            true
        } else {
            false
        }
    }

    /// Ctrl+D in the piano roll: duplicates the effective selection
    /// right after itself as one undo entry. The selection is
    /// snapshotted exactly as copy does (beats relative to the
    /// earliest selected start), then reinserted at the snapped
    /// selection end — the same span logic as
    /// `duplicate_selected_clip_keyboard` (the clip end snapped up
    /// to the current division) — and the copies become the
    /// selection, located by value like a paste.
    fn duplicate_selected_notes_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        if self.core.is_none() {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return;
        }
        let notes = self.piano_notes.get();
        let indexes: Vec<usize> = self
            .keyboard_effective_selected_notes()
            .into_iter()
            .filter(|index| *index < notes.len())
            .collect();
        if indexes.is_empty() {
            self.set_transport_feedback("No note selected".to_owned());
            return;
        }
        let min_start = indexes
            .iter()
            .map(|index| notes[*index].start_beat)
            .fold(f32::INFINITY, f32::min);
        let max_end = indexes
            .iter()
            .map(|index| notes[*index].start_beat + notes[*index].length_beats)
            .fold(f32::NEG_INFINITY, f32::max);
        let step = self.clipboard_snap_step();
        let target = (f64::from(max_end) / f64::from(step)).ceil() * f64::from(step);
        let copies: Vec<PianoNote> = indexes
            .iter()
            .map(|index| {
                let mut copy = notes[*index].clone();
                copy.start_beat = target as f32 + (copy.start_beat - min_start).max(0.0);
                copy
            })
            .collect();
        let count = copies.len();
        let mut all = notes;
        all.extend(copies.iter().cloned());
        if self.keyboard_replace_notes(all) {
            // The replace republishes sorted by track/start/pitch, so
            // locate each copy by value (claiming matches), as paste
            // does for its pasted notes.
            let republished = self.piano_notes.get();
            let mut claimed = vec![false; republished.len()];
            let mut found: Vec<usize> = Vec::new();
            for expected in &copies {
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
            if !found.is_empty() {
                self.selected_note.set(found.first().copied());
                self.selected_notes.set(found);
            }
            self.status.set(format!("{count} NOTES DUPLICATED"));
        }
    }

    /// Ctrl+C in the arrangement: snapshots the primary selected clip
    /// for a later paste. Read-only, so neither the edit lock nor a
    /// per-clip lock gates the copy itself.
    fn copy_selected_clip_keyboard(&self) -> bool {
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let mut group: Vec<ArrangeClipClipboardEntry> = Vec::new();
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            group.push(ArrangeClipClipboardEntry {
                track_id: *track_id,
                clip_id: *clip_id,
                is_midi: clip.midi,
                midi_onsets: clip.midi_onsets,
                start_beat: clip.start_beat,
                len_beats: clip.length_beats,
            });
        }
        if group.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let primary_index = self
            .selected_clip
            .get()
            .and_then(|(track_id, clip_id)| {
                group
                    .iter()
                    .position(|entry| entry.track_id == track_id && entry.clip_id == clip_id)
            })
            .unwrap_or(0);
        let primary = &group[primary_index];
        let count = group.len();
        self.arrange_clip_clipboard.set(Some(ArrangeClipClipboard {
            track_id: primary.track_id,
            clip_id: primary.clip_id,
            is_midi: primary.is_midi,
            midi_onsets: primary.midi_onsets,
            start_beat: primary.start_beat,
            len_beats: primary.len_beats,
            group,
        }));
        self.status.set(if count == 1 {
            "CLIP COPIED".to_owned()
        } else {
            format!("{count} CLIPS COPIED")
        });
        true
    }

    /// Ctrl/Cmd+Alt+Shift+V / Arrange menu: duplicates the selected
    /// clips at the snapped playhead with their relative layout preserved
    /// through the same group paste transaction, selecting the copies and
    /// reporting N CLIPS DUPLICATED TO PLAYHEAD.
    fn duplicate_selected_clips_to_playhead_action(&self) -> bool {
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
        let mut group: Vec<ArrangeClipClipboardEntry> = Vec::new();
        for (track_id, clip_id) in &effective {
            let Some(clip) = tracks
                .iter()
                .find(|track| track.id == *track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            else {
                continue;
            };
            group.push(ArrangeClipClipboardEntry {
                track_id: *track_id,
                clip_id: *clip_id,
                is_midi: clip.midi,
                midi_onsets: clip.midi_onsets,
                start_beat: clip.start_beat,
                len_beats: clip.length_beats,
            });
        }
        if group.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let count = group.len();
        let primary = group[0].clone();
        let snapshot = ArrangeClipClipboard {
            track_id: primary.track_id,
            clip_id: primary.clip_id,
            is_midi: primary.is_midi,
            midi_onsets: primary.midi_onsets,
            start_beat: primary.start_beat,
            len_beats: primary.len_beats,
            group,
        };
        if self.paste_clip_group_keyboard(&snapshot) {
            self.status
                .set(format!("{count} CLIPS DUPLICATED TO PLAYHEAD"));
            true
        } else {
            false
        }
    }

    /// Ctrl+X in the arrangement: copy, then delete through
    /// `delete_arrange_clip`. The copy is read-only (no undo entry),
    /// so the cut composes to exactly the delete's undo entry — the
    /// same granularity as separate Ctrl+C then Delete, whose batch
    /// path wraps its own transaction. When the copy fails (nothing
    /// selected) the delete never runs; when the delete refuses
    /// (edit lock / locked clip) the clipboard snapshot stays, just
    /// as a successful Ctrl+C would leave it.
    fn cut_selected_clip_keyboard(&self) {
        if !self.copy_selected_clip_keyboard() {
            return;
        }
        self.delete_arrange_clip();
    }

    /// Multi-clip paste: recreates every copied clip at the snapped
    /// playhead offset by its relative position from the selection
    /// earliest start, inside one undo transaction (audio via
    /// duplicate_region, MIDI groups via reposition_midi_notes copy),
    /// then selects the pasted copies.
    fn paste_clip_group_keyboard(&self, snapshot: &ArrangeClipClipboard) -> bool {
        let origin = self.clipboard_snapped_playhead();
        self.paste_clip_group_at_origin_keyboard(snapshot, origin)
    }

    /// Ctrl+Shift+V in ARRANGE / Edit menu: pastes the copied clip group
    /// back at its original earliest start beat, selecting the copies.
    fn paste_clips_at_original_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(snapshot) = self.arrange_clip_clipboard.get() else {
            self.set_transport_feedback("Clipboard empty".to_owned());
            return false;
        };
        let count = snapshot.group.len().max(1);
        let min_start = snapshot
            .group
            .iter()
            .map(|entry| f64::from(entry.start_beat))
            .fold(f64::INFINITY, f64::min);
        if !min_start.is_finite() {
            self.set_transport_feedback("Clipboard empty".to_owned());
            return false;
        }
        if self.paste_clip_group_at_origin_keyboard(&snapshot, min_start) {
            self.status
                .set(format!("{count} CLIPS PASTED AT ORIGINAL POSITION"));
            true
        } else {
            false
        }
    }

    fn paste_clip_group_at_origin_keyboard(
        &self,
        snapshot: &ArrangeClipClipboard,
        origin: f64,
    ) -> bool {
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Paste clip FAILED".to_owned());
            return false;
        };
        let min_start = snapshot
            .group
            .iter()
            .map(|entry| f64::from(entry.start_beat))
            .fold(f64::INFINITY, f64::min);
        let tracks = self.tracks.get();
        enum PastePlan {
            Audio {
                track_id: u32,
                clip_id: u32,
                target: f64,
            },
            Midi {
                track_id: u32,
                onsets: (u64, u64),
                target: f64,
            },
        }
        let mut plans: Vec<PastePlan> = Vec::new();
        let mut skipped = 0usize;
        for entry in &snapshot.group {
            let clip = tracks
                .iter()
                .find(|track| track.id == entry.track_id)
                .and_then(|track| {
                    if entry.is_midi {
                        match entry.midi_onsets {
                            Some(onsets) => track
                                .clips
                                .iter()
                                .find(|clip| clip.midi_onsets == Some(onsets)),
                            None => track.clips.iter().find(|clip| clip.id == entry.clip_id),
                        }
                    } else {
                        track
                            .clips
                            .iter()
                            .find(|clip| clip.id == entry.clip_id && !clip.midi)
                    }
                });
            let Some(clip) = clip else {
                skipped += 1;
                continue;
            };
            if clip.locked {
                skipped += 1;
                continue;
            }
            let target = origin + (f64::from(entry.start_beat) - min_start);
            if entry.is_midi {
                let Some(onsets) = entry.midi_onsets.or(clip.midi_onsets) else {
                    skipped += 1;
                    continue;
                };
                plans.push(PastePlan::Midi {
                    track_id: entry.track_id,
                    onsets,
                    target,
                });
            } else if clip.id > 0 {
                plans.push(PastePlan::Audio {
                    track_id: entry.track_id,
                    clip_id: clip.id as u32,
                    target,
                });
            } else {
                skipped += 1;
            }
        }
        if plans.is_empty() {
            let _ = engine_checked(false, "Paste clip", |msg| self.set_transport_feedback(msg));
            return false;
        }
        core.begin_undo_transaction("Paste Clips");
        let mut created: Vec<(u32, i32)> = Vec::new();
        let mut midi_starts: Vec<(u32, u64)> = Vec::new();
        for plan in plans {
            match plan {
                PastePlan::Audio {
                    track_id,
                    clip_id,
                    target,
                } => {
                    let new_id = core.duplicate_region(track_id, clip_id, target);
                    if new_id == 0 {
                        abort_undo_checked(&core, "Paste clips", |msg| {
                            self.set_transport_feedback(msg)
                        });
                        self.refresh_arrange_state(&core);
                        let _ = engine_checked(false, "Paste clip", |msg| {
                            self.set_transport_feedback(msg)
                        });
                        return false;
                    }
                    created.push((track_id, new_id as i32));
                }
                PastePlan::Midi {
                    track_id,
                    onsets,
                    target,
                } => {
                    let delta = target - core.samples_to_beats(onsets.0);
                    let Some(start) =
                        core.reposition_midi_notes(track_id, onsets.0..onsets.1, delta, true)
                    else {
                        abort_undo_checked(&core, "Paste clips", |msg| {
                            self.set_transport_feedback(msg)
                        });
                        self.refresh_arrange_state(&core);
                        let _ = engine_checked(false, "Paste clip", |msg| {
                            self.set_transport_feedback(msg)
                        });
                        return false;
                    };
                    midi_starts.push((track_id, start));
                }
            }
        }
        let ended = end_undo_checked(&core, "Paste clips", |msg| self.set_transport_feedback(msg));
        self.refresh_arrange_state(&core);
        if !ended {
            return false;
        }
        let refreshed = self.tracks.get();
        for (track_id, start) in midi_starts {
            if let Some(clip) = refreshed
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| {
                    track.clips.iter().find(|clip| {
                        clip.midi_onsets
                            .is_some_and(|(first, after)| (first..after).contains(&start))
                    })
                })
            {
                created.push((track_id, clip.id));
            }
        }
        let Some(first) = created.first().copied() else {
            self.set_transport_feedback("No clip pasted".to_owned());
            return false;
        };
        let onsets = refreshed
            .iter()
            .find(|track| track.id == first.0)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == first.1))
            .and_then(|clip| clip.midi_onsets);
        self.selected_clip.set(Some(first));
        self.selected_clips
            .set(created.iter().skip(1).copied().collect());
        self.selected_midi_onsets.set(onsets);
        self.piano_track.set(first.0);
        let count = created.len();
        let mut message = format!("{count} CLIPS PASTED");
        if skipped > 0 {
            message.push_str(&format!(" · {skipped} SKIPPED"));
        }
        self.status.set(message);
        true
    }
}
