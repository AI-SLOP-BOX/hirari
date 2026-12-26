

impl HirariAmeApp {


    /// Ctrl+V in the arrangement: duplicates the copied clip at the
    /// snapped playhead and selects the result. The public core APIs
    /// place copies directly at an explicit target — `duplicate_region`
    /// for audio, and `reposition_midi_notes(..., copy = true)` (the
    /// call behind `duplicate_midi_clip`, with the playhead instead of
    /// the adjacent target) for MIDI groups — so there is no
    /// duplicate-then-move chain (`move_region_to_sample` is
    /// crate-private to the bridge) and no compensating undo: a
    /// refusal leaves the arrangement untouched and reports FAILED.
    fn paste_clip_clipboard_keyboard(&self) {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return;
        }
        let Some(snapshot) = self.arrange_clip_clipboard.get() else {
            self.set_transport_feedback("Clipboard empty".to_owned());
            return;
        };
        if snapshot.group.len() > 1 {
            let _ = self.paste_clip_group_keyboard(&snapshot);
            return;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Paste clip FAILED".to_owned());
            return;
        };
        let tracks = self.tracks.get();
        let clip = tracks
            .iter()
            .find(|track| track.id == snapshot.track_id)
            .and_then(|track| {
                if snapshot.is_midi {
                    match snapshot.midi_onsets {
                        Some(onsets) => track
                            .clips
                            .iter()
                            .find(|clip| clip.midi_onsets == Some(onsets)),
                        None => track.clips.iter().find(|clip| clip.id == snapshot.clip_id),
                    }
                } else {
                    track
                        .clips
                        .iter()
                        .find(|clip| clip.id == snapshot.clip_id && !clip.midi)
                }
            })
            .cloned();
        let Some(clip) = clip else {
            let _ = engine_checked(false, "Paste clip", |msg| self.set_transport_feedback(msg));
            return;
        };
        if clip.locked {
            self.set_transport_feedback("Selected clip is locked".to_owned());
            return;
        }
        let target = self.clipboard_snapped_playhead();
        if snapshot.is_midi {
            let Some(onsets) = snapshot.midi_onsets.or(clip.midi_onsets) else {
                let _ = engine_checked(false, "Paste clip", |msg| self.set_transport_feedback(msg));
                return;
            };
            let delta = target - core.samples_to_beats(onsets.0);
            let copied =
                core.reposition_midi_notes(snapshot.track_id, onsets.0..onsets.1, delta, true);
            let Some(start) = copied else {
                let _ = engine_checked(false, "Paste clip", |msg| self.set_transport_feedback(msg));
                return;
            };
            self.refresh_arrange_state(&core);
            let selected = self.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == snapshot.track_id)
                    .and_then(|track| {
                        track
                            .clips
                            .iter()
                            .find(|clip| {
                                clip.midi_onsets
                                    .is_some_and(|(first, after)| (first..after).contains(&start))
                            })
                            .map(|clip| (clip.id, clip.midi_onsets))
                    })
            });
            self.selected_midi_onsets
                .set(selected.and_then(|(_, onsets)| onsets));
            self.selected_clip
                .set(selected.map(|(id, _)| (snapshot.track_id, id)));
            self.selected_clips.set(Vec::new());
            self.piano_track.set(snapshot.track_id);
            self.status.set("CLIP PASTED".to_owned());
            return;
        }
        if clip.id <= 0 {
            let _ = engine_checked(false, "Paste clip", |msg| self.set_transport_feedback(msg));
            return;
        }
        let new_id = core.duplicate_region(snapshot.track_id, clip.id as u32, target);
        if engine_checked(new_id != 0, "Paste clip", |msg| {
            self.set_transport_feedback(msg)
        }) {
            self.refresh_arrange_state(&core);
            self.selected_clip
                .set(Some((snapshot.track_id, new_id as i32)));
            self.selected_clips.set(Vec::new());
            self.status.set("CLIP PASTED".to_owned());
        }
    }

    /// Escape outside the load/freeze overlays: cancels a live canvas
    /// drag. Only preview-only gestures are cleared here (they commit
    /// to the engine on release, so dropping the state cancels them);
    /// the tempo drag mirrors its pointer-Cancelled phase, which
    /// likewise only drops the tracking state. Live-engine drags
    /// (mixer/EQ/warp) have no app-level cancel API and are left
    /// alone. Returns true when a drag was cancelled.
    fn cancel_active_canvas_drag_keyboard(&mut self) -> bool {
        let mut cancelled = false;
        if self.tempo_drag.take().is_some() {
            cancelled = true;
        }
        if self.move_clip.is_some() {
            cancelled = true;
            self.move_clip = None;
            self.move_copy = false;
            self.move_midi_onsets = None;
            self.move_destination = None;
            self.move_audio_across_tracks = false;
            self.move_delta_beats = 0.0;
            self.dirty_layout
                .set(self.dirty_layout.get().wrapping_add(1));
        }
        if self.trim_clip.is_some() {
            cancelled = true;
            self.trim_clip = None;
            self.trim_delta_beats = 0.0;
        }
        if self.slip_clip.is_some() {
            cancelled = true;
            self.slip_clip = None;
            self.slip_delta_beats = 0.0;
        }
        if self.clip_fade_drag.is_some()
            || self.clip_gain_drag.is_some()
            || self.clip_fade_preview.is_some()
            || self.clip_gain_preview.is_some()
        {
            cancelled = true;
            self.clear_clip_level_preview();
        }
        if self.auto_edit.take().is_some() {
            cancelled = true;
        }
        if self.arranger_lane_drag.take().is_some() {
            cancelled = true;
        }
        if self.marker_chip_drag().is_some() {
            cancelled = true;
            self.clear_marker_chip_drag();
        }
        if self.arrange_marquee.take().is_some() {
            cancelled = true;
        }
        if self.piano_marquee.take().is_some() {
            cancelled = true;
        }
        if self.notation_marquee.take().is_some() {
            cancelled = true;
        }
        if self.piano_edit.take().is_some() {
            cancelled = true;
        }
        if self.piano_velocity_drag.take().is_some() {
            cancelled = true;
            if let Some(core) = self.core.clone() {
                republish_notes_from_engine(&core, &self.piano_notes);
            }
        }
        if self.seeking || self.panning {
            cancelled = true;
            self.seeking = false;
            self.panning = false;
        }
        cancelled
    }

}
