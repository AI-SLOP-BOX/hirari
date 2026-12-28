

impl HirariAmeApp {

    /// Pointer travel since the lane press, in logical pixels. Clicks
    /// within this distance select; beyond it the press becomes a seek drag.
    pub(in crate::ameui) fn click_distance(&self, event: &CanvasPointerEvent) -> f64 {
        (event.x - self.down_x).hypot(event.y - self.down_y)
    }

    pub(in crate::ameui) fn update_clip_move_preview(&mut self, event: &CanvasPointerEvent) {
        let pixels_per_beat = f64::from(self.arrange_geometry.px_per_beat);
        let delta = if pixels_per_beat > 0.0 && (event.x - self.down_x).abs() > 4.0 {
            let raw = (event.x - self.down_x) / pixels_per_beat;
            let step = 4.0 / f64::from(self.arrange_snap_division.get().max(1.0));
            ((raw / step).round() * step) as f32
        } else {
            0.0
        };
        let delta = delta.max(-self.move_start_beat);
        let destination = self.clip_drop_track(event.y);
        if delta != self.move_delta_beats || destination != self.move_destination {
            self.move_delta_beats = delta;
            self.move_destination = destination;
            self.dirty_layout
                .set(self.dirty_layout.get().wrapping_add(1));
            // Live drag telemetry: name, destination track and the snapped
            // target beat show on the status line while the clip moves.
            if let Some((source_track, source_clip)) = self.move_clip {
                let tracks = self.tracks.get();
                if let Some(clip) = tracks
                    .iter()
                    .find(|track| track.id == source_track)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == source_clip))
                {
                    let target_beat = (clip.start_beat + delta).max(0.0);
                    let clip_name = if clip.name.trim().is_empty() {
                        format!("CLIP {source_clip}")
                    } else {
                        clip.name.clone()
                    };
                    let dest_name = destination.and_then(|id| {
                        tracks
                            .iter()
                            .find(|track| track.id == id)
                            .map(|track| track.name.clone())
                    });
                    self.status.set(match (destination, dest_name) {
                        (Some(dest), Some(dest_name)) if dest != source_track => format!(
                            "MOVE {clip_name} → {} @ {target_beat:.2} BEATS",
                            dest_name.trim()
                        ),
                        _ => format!("MOVE {clip_name} @ {target_beat:.2} BEATS"),
                    });
                }
            }
        }
    }

    pub(in crate::ameui) fn clip_drop_track(&self, y: f64) -> Option<u32> {
        let (source, _) = self.move_clip?;
        let geometry = self.arrange_geometry;
        if !y.is_finite() || y < f64::from(geometry.ruler_height) || geometry.lane_height <= 0.0 {
            return None;
        }
        let lane =
            ((y - f64::from(geometry.ruler_height)) / f64::from(geometry.lane_height)) as usize;
        self.tracks.with(|tracks| {
            tracks
                .iter()
                .filter(|track| !matches!(track.kind.trim(), "Bus" | "Aux"))
                .nth(lane)
                .filter(|track| {
                    track.id == source
                        || if self.move_midi_onsets.is_some() {
                            track.is_midi_track()
                        } else {
                            self.move_audio_across_tracks
                                && matches!(track.kind.trim(), "Audio" | "Vocal")
                        }
                })
                .map(|track| track.id)
        })
    }

    /// Clamps a trim beat delta through the dock fraction math, so
    /// the preview and the commit agree: fractions clamp to [0, 1] with a
    /// positive span, then convert back to beats.
    pub(in crate::ameui) fn clamped_trim_delta(&self, snapped: f32) -> f32 {
        let Some((track_id, clip_id)) = self.trim_clip else {
            return 0.0;
        };
        let tracks = self.tracks.get();
        let Some(clip) = tracks
            .iter()
            .find(|track| track.id == track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
        else {
            return 0.0;
        };
        let span = clip.trim_end - clip.trim_start;
        if span <= 0.0 || clip.length_beats <= 0.0 {
            return 0.0;
        }
        let fraction_delta = snapped / clip.length_beats.max(0.0001) * span;
        let next = match self.trim_edge {
            TrimEdge::Left => (clip.trim_start + fraction_delta)
                .max(0.0)
                .min(clip.trim_end - 0.0001),
            TrimEdge::Right => (clip.trim_end + fraction_delta)
                .max(clip.trim_start + 0.0001)
                .min(1.0),
        };
        let orig = match self.trim_edge {
            TrimEdge::Left => clip.trim_start,
            TrimEdge::Right => clip.trim_end,
        };
        (next - orig) / span * clip.length_beats
    }

    /// Clamps a snapped slip delta against the media bounds the engine
    /// enforces: the source window may shift but never leave the base
    /// media, so the delta lives in
    /// `[-trim_start\u301c1-trim_end]` span-beat space.
    pub(in crate::ameui) fn clamped_slip_delta(&self, snapped: f32) -> f32 {
        let Some((track_id, clip_id)) = self.slip_clip else {
            return 0.0;
        };
        let tracks = self.tracks.get();
        let Some(clip) = tracks
            .iter()
            .find(|track| track.id == track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
        else {
            return 0.0;
        };
        let span = (clip.trim_end - clip.trim_start).max(0.0001);
        if clip.length_beats <= 0.0 {
            return 0.0;
        }
        let min = (0.0 - clip.trim_start) / span * clip.length_beats;
        let max = (1.0 - clip.trim_end) / span * clip.length_beats;
        snapped.clamp(min, max)
    }

    /// During the gesture only the canvas changes. The engine records one
    /// scalar edit on release, with the untouched values as its undo baseline.
    pub(in crate::ameui) fn update_clip_level_preview(&mut self, event: &CanvasPointerEvent) {
        if self.clip_fade_drag.is_none() && self.clip_gain_drag.is_none() {
            return;
        }
        if self.clip_fade_preview.is_none()
            && self.clip_gain_preview.is_none()
            && self.click_distance(event) <= 4.0
        {
            return;
        }
        if let Some((track, clip, edge, (fade_in, fade_out), down_x, width)) = self.clip_fade_drag {
            let delta = ((event.x - down_x) / f64::from(width)) as f32;
            let (fade_in, fade_out) = match edge {
                ClipFadeEdge::In => ((fade_in + delta).clamp(0.0, 1.0), fade_out),
                ClipFadeEdge::Out => (fade_in, (fade_out - delta).clamp(0.0, 1.0)),
            };
            self.clip_fade_preview = Some((track, clip, fade_in, fade_out));
        }
        if let Some((track, clip, original, down_y, height)) = self.clip_gain_drag {
            let delta = 2.0 * ((down_y - event.y) / f64::from(height)) as f32;
            self.clip_gain_preview = Some((track, clip, (original + delta).clamp(0.0, 2.0)));
        }
        if let Some((_, _, fade_in, fade_out)) = self.clip_fade_preview {
            self.status.set(format!(
                "FADE IN {:.0}% · OUT {:.0}%",
                fade_in * 100.0,
                fade_out * 100.0
            ));
        } else if let Some((_, _, gain)) = self.clip_gain_preview {
            let db = if gain <= 0.001 {
                "−∞".to_owned()
            } else {
                format!("{:+.1}", 20.0 * gain.log10())
            };
            self.status.set(format!("CLIP GAIN {db} dB"));
        }
        self.dirty_layout
            .set(self.dirty_layout.get().wrapping_add(1));
    }

    pub(in crate::ameui) fn clear_clip_level_preview(&mut self) {
        self.clip_fade_drag = None;
        self.clip_gain_drag = None;
        let faded = self.clip_fade_preview.take().is_some();
        let gained = self.clip_gain_preview.take().is_some();
        if faded || gained {
            self.dirty_layout
                .set(self.dirty_layout.get().wrapping_add(1));
        }
    }

    pub(in crate::ameui) fn commit_clip_fades(&mut self) {
        let Some((_, _, _, original, _, _)) = self.clip_fade_drag else {
            return;
        };
        let Some((track, clip, fade_in, fade_out)) = self.clip_fade_preview else {
            return;
        };
        if original == (fade_in, fade_out) || self.arrange_locked.get() {
            return;
        }
        if let Some(core) = &self.core {
            if core.set_region_fades(track, clip as u32, fade_in, fade_out) {
                self.refresh_arrange_state(core);
                self.status.set(format!(
                    "FADES IN {:.0}% OUT {:.0}%",
                    fade_in * 100.0,
                    fade_out * 100.0
                ));
            } else {
                self.status.set("CLIP FADE CHANGE REJECTED".to_owned());
            }
        }
    }

    pub(in crate::ameui) fn commit_clip_gain(&mut self) {
        let Some((_, _, original, _, _)) = self.clip_gain_drag else {
            return;
        };
        let Some((track, clip, gain)) = self.clip_gain_preview else {
            return;
        };
        if original == gain || self.arrange_locked.get() {
            return;
        }
        if let Some(core) = &self.core {
            if core.set_region_gain(track, clip as u32, gain) {
                self.refresh_arrange_state(core);
                let db = if gain <= 0.001 {
                    "−∞".to_owned()
                } else {
                    format!("{:+.1}", 20.0 * gain.log10())
                };
                self.status.set(format!("CLIP GAIN {db} dB"));
            } else {
                self.status.set("CLIP GAIN CHANGE REJECTED".to_owned());
            }
        }
    }

    pub(in crate::ameui) fn commit_clip_trim(&mut self) {
        let Some((track_id, clip_id)) = self.trim_clip else {
            return;
        };
        if self.trim_delta_beats.abs() <= 0.0001 {
            return;
        }
        // Locked arrange refuses, like the fades/gain/move committers:
        // the commit is the authority even if a drag armed earlier.
        if self.arrange_locked.get() {
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let tracks = self.tracks.get();
        let Some(clip) = tracks
            .iter()
            .find(|track| track.id == track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
        else {
            return;
        };
        let span = clip.trim_end - clip.trim_start;
        if span <= 0.0 || clip.length_beats <= 0.0 {
            return;
        }
        let fraction_delta = self.trim_delta_beats / clip.length_beats.max(0.0001) * span;
        let (next_start, next_end) = match self.trim_edge {
            TrimEdge::Left => (
                (clip.trim_start + fraction_delta)
                    .max(0.0)
                    .min(clip.trim_end - 0.0001),
                clip.trim_end,
            ),
            TrimEdge::Right => (
                clip.trim_start,
                (clip.trim_end + fraction_delta)
                    .max(clip.trim_start + 0.0001)
                    .min(1.0),
            ),
        };
        if next_start >= next_end {
            return;
        }
        core.begin_undo_transaction("Trim Selected Clips");
        let trimmed = core.set_region_trim(track_id, clip_id as u32, next_start, next_end);
        if !engine_checked(trimmed, "Clip trim", |msg| self.set_transport_feedback(msg)) {
            abort_undo_checked(&core, "Clip trim", |msg| {
                let current = self.transport_feedback.get();
                self.transport_feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
            return;
        }
        // The edit applied even if the undo commit fails: refresh either
        // way (the failure is reported through the feedback slot).
        let _ended = end_undo_checked(&core, "Clip trim", |msg| self.set_transport_feedback(msg));
        self.refresh_arrange_state(&core);
    }

    /// Commits an Alt-drag slip: the source window shifts by the dragged
    /// delta (translated from timeline beats into source samples through
    /// the engine's own tempo map) while the timeline placement stays
    /// fixed. One undo entry on release, like the move/trim committers.
    pub(in crate::ameui) fn commit_clip_slip(&mut self) {
        let Some((track_id, clip_id)) = self.slip_clip else {
            return;
        };
        let delta_beats = self.slip_delta_beats;
        if delta_beats.abs() <= 0.0001 {
            return;
        }
        // Locked arrange refuses, like the fades/gain/move committers:
        // the commit is the authority even if a drag armed earlier.
        if self.arrange_locked.get() {
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let magnitude = core.beats_to_samples(delta_beats.abs().into()) as f64;
        let delta_samples = if delta_beats < 0.0 {
            -magnitude
        } else {
            magnitude
        };
        core.begin_undo_transaction("Slip Selected Clips");
        let slipped = core.slip_region(track_id, clip_id as u32, delta_samples);
        if !engine_checked(slipped, "Clip slip", |msg| self.set_transport_feedback(msg)) {
            abort_undo_checked(&core, "Clip slip", |msg| {
                let current = self.transport_feedback.get();
                self.transport_feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
            return;
        }
        let _ended = end_undo_checked(&core, "Clip slip", |msg| self.set_transport_feedback(msg));
        self.refresh_arrange_state(&core);
    }

    /// Commits the piano-roll gesture as one full note-list replace,
    /// mirroring the `sync_midi_notes_to_core` path: every note
    /// keeps its authoring contract, the replace is one undo
    /// transaction, and the roll republishes from the engine after.
    pub(in crate::ameui) fn commit_piano_edit(&mut self) {
        let Some(edit) = self.piano_edit.take() else {
            return;
        };
        if self.core.is_none() {
            return;
        }
        let track_id = self.piano_track.get();
        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
        let mut notes = self.piano_notes.get();
        match edit.kind {
            PianoEditKind::Add => {
                let start = (edit.orig_start / step).round() * step;
                let length = edit.delta_beats.max(step);
                notes.push(PianoNote {
                    track_id,
                    region_id: 0,
                    pitch: edit.orig_pitch,
                    midi_channel: 0,
                    articulation: 0,
                    velocity: 100,
                    start_beat: start.max(0.0),
                    length_beats: length,
                    lyric: String::new(),
                    phoneme: String::new(),
                    pitch_curve_cents: Vec::new(),
                    vibrato_depth_cents: 0,
                    vibrato_rate_millihz: 5_000,
                    portamento_samples: 0,
                    probability: 100,
                    repeat_count: 1,
                    take_id: 0,
                    voice: edit.voice.min(3),
                    grace: false,
                    stem_up: None,
                    fermata: false,
                    volta: 0,
                    slur_start: false,
                    slur_end: false,
                    hairpin: 0,
                    breath: false,
                    ottava: 0,
                    ornament: 0,
                    arpeggio: false,
                    tremolo: 0,
                    gliss_start: false,
                    gliss_end: false,
                    cue: false,
                    harmonic: false,
                    fingering: 0,
                    let_ring: false,
                    slash_head: false,
                    string_number: 0,
                    parenthesized: false,
                    note_expression: Vec::new(),
                
                    muted: false,});
            }
            PianoEditKind::Move => {
                let Some(index) = edit.note_index else {
                    return;
                };
                if edit.copy {
                    let Some(mut cloned) = notes.get(index).cloned() else {
                        return;
                    };
                    cloned.start_beat = (edit.orig_start + edit.delta_beats).max(0.0);
                    cloned.pitch =
                        (i32::from(edit.orig_pitch) + edit.delta_pitches).clamp(0, 127) as u8;
                    notes.push(cloned);
                    // Group copy-drag clones every other selected note too.
                    for (other_index, other_pitch, other_start) in &edit.others {
                        if let Some(mut other) = notes.get(*other_index).cloned() {
                            other.start_beat = (other_start + edit.delta_beats).max(0.0);
                            other.pitch =
                                (i32::from(*other_pitch) + edit.delta_pitches).clamp(0, 127) as u8;
                            notes.push(other);
                        }
                    }
                } else if let Some(note) = notes.get_mut(index) {
                    note.start_beat = (edit.orig_start + edit.delta_beats).max(0.0);
                    note.pitch =
                        (i32::from(edit.orig_pitch) + edit.delta_pitches).clamp(0, 127) as u8;
                    // The rest of a multi-selection rides the same delta,
                    // each from its own original pitch/start.
                    for (other_index, other_pitch, other_start) in &edit.others {
                        if let Some(other) = notes.get_mut(*other_index) {
                            other.start_beat = (other_start + edit.delta_beats).max(0.0);
                            other.pitch =
                                (i32::from(*other_pitch) + edit.delta_pitches).clamp(0, 127) as u8;
                        }
                    }
                } else {
                    return;
                }
            }
            PianoEditKind::Resize => {
                if let Some(note) = edit.note_index.and_then(|index| notes.get_mut(index)) {
                    note.length_beats = (edit.orig_length + edit.delta_beats).max(step);
                } else {
                    return;
                }
            }
        }
        self.replace_notes(notes);
        self.selected_note.set(None);
        // Indexes refer to the pre-edit list; the republished notes may
        // be reordered, so a stale multi-selection must not survive.
        self.selected_notes.set(Vec::new());
    }

    pub(in crate::ameui) fn replace_notes(&self, notes: Vec<PianoNote>) {
        if let Some(core) = self.core.clone() {
            let before = self.transport_feedback.get();
            let ok = replace_notes(
                &core,
                &self.piano_notes,
                notes,
                Some(&self.transport_feedback),
            );
            // Undo commit/abort failures already reported a specific
            // message through the feedback slot; only a plain refusal
            // (feedback unchanged) gets the generic primary message.
            if !ok && self.transport_feedback.get() == before {
                self.set_transport_feedback("MIDI edit FAILED".to_owned());
            }
        }
    }

    /// Commits the dragged clip move through the engine, mirroring the
    /// `on_clip_moved` path: one undo transaction, sync-group aware,
    /// abort on failure, immediate layout refresh on success.
    pub(in crate::ameui) fn commit_clip_move(&mut self) {
        let Some((track_id, clip_id)) = self.move_clip else {
            return;
        };
        let delta = self.move_delta_beats;
        if self.arrange_locked.get() {
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let tracks = self.tracks.get();
        let Some(clip) = tracks
            .iter()
            .find(|track| track.id == track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
        else {
            return;
        };
        let next = (clip.start_beat + delta).max(0.0);
        let Some(destination) = self.move_destination else {
            self.set_transport_feedback("Choose a compatible destination track".to_owned());
            return;
        };
        // A drag that started on a clip inside a multi-selection moves
        // the whole selection as one undo transaction when possible.
        if self.commit_group_clip_move(&core, &tracks, (track_id, clip_id), destination) {
            return;
        }
        if let Some((first, after)) = self.move_midi_onsets {
            if destination == track_id && delta == 0.0 && !self.move_copy {
                return;
            }
            if clip.midi_onsets == Some((first, after)) && clip.start_beat == self.move_start_beat {
                let offset = if next == 0.0 && delta != 0.0 {
                    -core.samples_to_beats(first)
                } else {
                    f64::from(delta)
                };
                let moved = if destination == track_id {
                    core.reposition_midi_notes(track_id, first..after, offset, self.move_copy)
                } else if self.move_copy {
                    core.copy_midi_notes_to_track(track_id, destination, first..after, offset)
                } else {
                    core.move_midi_notes_to_track(track_id, destination, first..after, offset)
                };
                self.select_edited_midi_clip(
                    &core,
                    destination,
                    moved,
                    if self.move_copy {
                        "MIDI CLIP DUPLICATED"
                    } else {
                        "MIDI CLIP MOVED"
                    },
                );
            }
            return;
        }
        if destination != track_id {
            if self.move_copy {
                core.begin_undo_transaction("Duplicate Selected Clips");
                let new_id = core.duplicate_region(track_id, clip_id as u32, f64::from(next));
                if new_id == 0
                    || !core.move_audio_region_to_track(track_id, destination, new_id, 0.0)
                {
                    self.set_transport_feedback(
                        "The audio clip could not be duplicated there".to_owned(),
                    );
                    abort_undo_checked(&core, "Duplicate clip", |msg| {
                        let current = self.transport_feedback.get();
                        self.transport_feedback.set(Some(match current {
                            Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                            None => msg,
                        }));
                    });
                    return;
                }
                let ended = end_undo_checked(&core, "Duplicate clip", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(&core);
                if ended {
                    self.selected_clip.set(Some((destination, new_id as i32)));
                    self.piano_track.set(destination);
                    self.status.set("AUDIO CLIP DUPLICATED".to_owned());
                }
                return;
            }
            if core.move_audio_region_to_track(
                track_id,
                destination,
                clip_id as u32,
                f64::from(delta),
            ) {
                self.selected_clip.set(Some((destination, clip_id)));
                self.piano_track.set(destination);
                self.refresh_arrange_state(&core);
                self.status.set("AUDIO CLIP MOVED".to_owned());
            } else {
                self.set_transport_feedback(
                    "The audio clip could not be moved to that track".to_owned(),
                );
            }
            return;
        }
        if self.move_copy {
            core.begin_undo_transaction("Duplicate Selected Clips");
            let new_id = core.duplicate_region(track_id, clip_id as u32, f64::from(next));
            if new_id == 0 {
                self.set_transport_feedback(
                    "The audio clip could not be duplicated there".to_owned(),
                );
                abort_undo_checked(&core, "Duplicate clip", |msg| {
                    let current = self.transport_feedback.get();
                    self.transport_feedback.set(Some(match current {
                        Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                        None => msg,
                    }));
                });
                return;
            }
            let ended = end_undo_checked(&core, "Duplicate clip", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(&core);
            if ended {
                self.selected_clip.set(Some((track_id, new_id as i32)));
                self.piano_track.set(track_id);
                self.status.set("AUDIO CLIP DUPLICATED".to_owned());
            }
            return;
        }
        if delta == 0.0 {
            return;
        }
        core.begin_undo_transaction("Move Selected Clips");
        let moved = if clip.sync_group > 0 {
            core.move_region_sync_group(track_id, clip_id as u32, f64::from(next))
        } else {
            core.move_region(track_id, clip_id as u32, f64::from(next))
        };
        if !engine_checked(moved, "Clip move", |msg| self.set_transport_feedback(msg)) {
            abort_undo_checked(&core, "Clip move", |msg| {
                let current = self.transport_feedback.get();
                self.transport_feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
            return;
        }
        let _ended = end_undo_checked(&core, "Clip move", |msg| self.set_transport_feedback(msg));
        self.refresh_arrange_state(&core);
    }
}
