

impl HirariAmeApp {


    /// Group move for a multi-selection drag. Returns true when the
    /// gesture was handled here (success, no-op, or abort with feedback);
    /// false falls back to the single-clip path. Members are clipped to
    /// eligible entries only: locked clips, region-linked MIDI groups,
    /// and clips whose lane-shifted target track is incompatible stay
    /// behind. Every member moves by the same beat delta (clamped per
    /// clip at beat zero) inside one undo transaction.
    pub(in crate::ameui) fn commit_group_clip_move(
        &mut self,
        core: &HirariCore,
        tracks: &[ArrangeTrack],
        grabbed: (u32, i32),
        destination: u32,
    ) -> bool {
        let effective = self.effective_selected_clips();
        if effective.len() < 2 || !effective.contains(&grabbed) {
            return false;
        }
        let visible = visible_arrange_tracks(tracks.to_vec());
        let Some(dest_lane) = visible.iter().position(|track| track.id == destination) else {
            return false;
        };
        let Some(src_lane) = visible.iter().position(|track| track.id == grabbed.0) else {
            return false;
        };
        let lane_offset = dest_lane as i32 - src_lane as i32;
        struct Member {
            key: (u32, i32),
            target_track: u32,
            midi_onsets: Option<(u64, u64)>,
            sync_group: u32,
            start_beat: f32,
        }
        let mut members: Vec<Member> = Vec::new();
        for key in &effective {
            let found = visible.iter().enumerate().find_map(|(lane, track)| {
                if track.id != key.0 {
                    return None;
                }
                track
                    .clips
                    .iter()
                    .find(|clip| clip.id == key.1)
                    .map(|clip| (lane, track, clip))
            });
            let Some((lane, track, clip)) = found else {
                continue;
            };
            if clip.locked {
                continue;
            }
            let target_lane = lane as i32 + lane_offset;
            let Some(target) = usize::try_from(target_lane)
                .ok()
                .and_then(|index| visible.get(index))
            else {
                continue;
            };
            if clip.midi {
                if clip.midi_onsets.is_none() || !target.is_midi_track() {
                    continue;
                }
            } else {
                if clip.id <= 0
                    || !matches!(target.kind.trim(), "Audio" | "Vocal")
                    || (target.id != track.id && clip.sync_group > 0)
                {
                    continue;
                }
            }
            members.push(Member {
                key: *key,
                target_track: target.id,
                midi_onsets: clip.midi_onsets,
                sync_group: clip.sync_group,
                start_beat: clip.start_beat,
            });
        }
        let Some(grabbed_member) = members.iter().find(|member| member.key == grabbed) else {
            return false;
        };
        if members.len() < 2 {
            return false;
        }
        // Stale-gesture guards, mirroring the single-clip MIDI path: the
        // engine state must still match what the press armed.
        if grabbed_member.start_beat != self.move_start_beat {
            return false;
        }
        if grabbed_member.midi_onsets.is_some()
            && self.move_midi_onsets != grabbed_member.midi_onsets
        {
            return false;
        }
        let delta = self.move_delta_beats;
        let copy = self.move_copy;
        if delta == 0.0 && lane_offset == 0 && !copy {
            return true;
        }
        core.begin_undo_transaction(if copy {
            "Duplicate Selected Clips"
        } else {
            "Move Selected Clips"
        });
        let mut remapped: Vec<(u32, i32)> = Vec::new();
        let mut grabbed_midi_start: Option<u64> = None;
        let mut grabbed_remapped: Option<(u32, i32)> = None;
        let mut moved_all = true;
        for member in &members {
            let delta_i = delta.max(-member.start_beat);
            let next_i = (member.start_beat + delta_i).max(0.0);
            if let Some((first, after)) = member.midi_onsets {
                let offset_i = if next_i == 0.0 && delta_i != 0.0 {
                    -core.samples_to_beats(first)
                } else {
                    f64::from(delta_i)
                };
                let result = if member.target_track == member.key.0 {
                    core.reposition_midi_notes(member.key.0, first..after, offset_i, copy)
                } else if copy {
                    core.copy_midi_notes_to_track(
                        member.key.0,
                        member.target_track,
                        first..after,
                        offset_i,
                    )
                } else {
                    core.move_midi_notes_to_track(
                        member.key.0,
                        member.target_track,
                        first..after,
                        offset_i,
                    )
                };
                match result {
                    Some(start) => {
                        if member.key == grabbed {
                            grabbed_midi_start = Some(start);
                        }
                    }
                    None => {
                        moved_all = false;
                        break;
                    }
                }
            } else if copy {
                let new_id =
                    core.duplicate_region(member.key.0, member.key.1 as u32, f64::from(next_i));
                if new_id == 0
                    || (member.target_track != member.key.0
                        && !core.move_audio_region_to_track(
                            member.key.0,
                            member.target_track,
                            new_id,
                            0.0,
                        ))
                {
                    moved_all = false;
                    break;
                }
                let key = (member.target_track, new_id as i32);
                if member.key == grabbed {
                    grabbed_remapped = Some(key);
                }
                remapped.push(key);
            } else if member.target_track == member.key.0 {
                let moved = if member.sync_group > 0 {
                    core.move_region_sync_group(
                        member.key.0,
                        member.key.1 as u32,
                        f64::from(next_i),
                    )
                } else {
                    core.move_region(member.key.0, member.key.1 as u32, f64::from(next_i))
                };
                if !moved {
                    moved_all = false;
                    break;
                }
                let key = (member.target_track, member.key.1);
                if member.key == grabbed {
                    grabbed_remapped = Some(key);
                }
                remapped.push(key);
            } else if core.move_audio_region_to_track(
                member.key.0,
                member.target_track,
                member.key.1 as u32,
                f64::from(delta_i),
            ) {
                let key = (member.target_track, member.key.1);
                if member.key == grabbed {
                    grabbed_remapped = Some(key);
                }
                remapped.push(key);
            } else {
                moved_all = false;
                break;
            }
        }
        if !moved_all {
            self.set_transport_feedback("Selected clips could not be moved together".to_owned());
            abort_undo_checked(core, "Group move", |msg| {
                let current = self.transport_feedback.get();
                self.transport_feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
            return true;
        }
        if !end_undo_checked(core, "Group move", |msg| self.set_transport_feedback(msg)) {
            // The moves applied even though the undo commit failed:
            // refresh from the engine and keep the gesture handled (the
            // bool means "handled", so the single-clip path must not rerun).
            self.refresh_arrange_state(core);
            return true;
        }
        let count = members.len();
        let verb = if copy { "DUPLICATED" } else { "MOVED" };
        if grabbed_member.midi_onsets.is_some() {
            // Synthetic MIDI clip ids are republished on refresh, so the
            // multi-selection is consumed; the primary clip is reselected
            // by its moved note range.
            self.selected_clips.set(Vec::new());
            if let Some(start) = grabbed_midi_start {
                self.select_edited_midi_clip(
                    core,
                    grabbed_member.target_track,
                    Some(start),
                    &format!("{count} CLIPS {verb}"),
                );
            } else {
                self.refresh_arrange_state(core);
                self.status.set(format!("{count} CLIPS {verb}"));
            }
        } else {
            self.selected_clips.set(remapped);
            self.selected_clip.set(grabbed_remapped);
            if let Some((grabbed_track, _)) = grabbed_remapped {
                self.piano_track.set(grabbed_track);
            }
            self.refresh_arrange_state(core);
            self.status.set(format!("{count} CLIPS {verb}"));
        }
        true
    }

    pub(in crate::ameui) fn duplicate_midi_clip(
        &self,
        core: &HirariCore,
        tracks: &[ArrangeTrack],
        track_id: u32,
        clip_id: i32,
    ) {
        if self.arrange_locked.get() {
            return;
        }
        let Some(clip) = tracks
            .iter()
            .find(|track| track.id == track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
        else {
            return;
        };
        let Some((first, after)) = clip.midi_onsets else {
            return;
        };
        let step = 4.0 / f64::from(self.arrange_snap_division.get().max(1.0));
        let end = f64::from(clip.start_beat + clip.length_beats);
        let target = (end / step).ceil() * step;
        let copied = core.reposition_midi_notes(
            track_id,
            first..after,
            target - core.samples_to_beats(first),
            true,
        );
        self.select_edited_midi_clip(core, track_id, copied, "MIDI CLIP DUPLICATED");
    }

    fn select_edited_midi_clip(
        &self,
        core: &HirariCore,
        track_id: u32,
        start: Option<u64>,
        success: &str,
    ) {
        let Some(start) = start else {
            self.set_transport_feedback("The MIDI clip could not be placed there".to_owned());
            return;
        };
        self.refresh_arrange_state(core);
        let selected = self.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| {
                    track.clips.iter().find(|clip| {
                        clip.midi_onsets
                            .is_some_and(|(first, after)| (first..after).contains(&start))
                    })
                })
                .map(|clip| (clip.id, clip.midi_onsets))
        });
        self.selected_midi_onsets
            .set(selected.and_then(|(_, onsets)| onsets));
        self.selected_clip
            .set(selected.map(|(id, _)| (track_id, id)));
        self.piano_track.set(track_id);
        self.status.set(success.to_owned());
    }

    /// The effective clip selection: Shift extras plus the primary clip,
    /// deduped. Single-selection callers see exactly the old behavior.
    pub(in crate::ameui) fn effective_selected_clips(&self) -> Vec<(u32, i32)> {
        let mut effective = self.selected_clips.get();
        if let Some(primary) = self.selected_clip.get() {
            if !effective.contains(&primary) {
                effective.push(primary);
            }
        }
        effective
    }

    pub(in crate::ameui) fn can_delete_arrange_clip(&self) -> bool {
        if self.arrange_locked.get() || self.auto_mode.get() {
            return false;
        }
        let single = self.selected_clip.get().is_some_and(|(track_id, id)| {
            self.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == id))
                    .is_some_and(|clip| {
                        !clip.locked
                            && (!clip.midi
                                || self
                                    .selected_midi_onsets
                                    .get()
                                    .is_some_and(|onsets| clip.midi_onsets == Some(onsets)))
                    })
            })
        });
        if single {
            return true;
        }
        // Batch delete is available when any selected clip is deletable
        // (locked and region-linked clips are skipped at commit time).
        let effective = self.effective_selected_clips();
        effective.len() > 1
            && self.tracks.with(|tracks| {
                effective.iter().any(|(track_id, clip_id)| {
                    tracks
                        .iter()
                        .find(|track| track.id == *track_id)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                        .is_some_and(|clip| {
                            !clip.locked && (*clip_id > 0 || clip.midi_onsets.is_some())
                        })
                })
            })
    }

    pub(in crate::ameui) fn delete_arrange_clip(&self) {
        if self.show_genesis.get()
            || self.close_confirm.get()
            || self.show_spotlight.get()
            || self.workspace_screen.get() != "ARRANGE"
            || !self.can_delete_arrange_clip()
        {
            return;
        }
        // Batch delete: every deletable clip in the effective multi-
        // selection goes inside one undo transaction. Locked clips and
        // region-linked MIDI groups (no standalone onsets range) stay.
        let effective = self.effective_selected_clips();
        if effective.len() > 1 {
            let Some(core) = &self.core else {
                return;
            };
            let fresh = Self::read_arrange_tracks(core);
            let mut midi_targets: Vec<(u32, (u64, u64))> = Vec::new();
            let mut audio_targets: Vec<(u32, u32)> = Vec::new();
            for key in &effective {
                let Some(clip) = fresh
                    .iter()
                    .find(|track| track.id == key.0)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == key.1))
                else {
                    continue;
                };
                if clip.locked {
                    continue;
                }
                if clip.id > 0 {
                    audio_targets.push((key.0, clip.id as u32));
                } else if let Some(onsets) = clip.midi_onsets {
                    midi_targets.push((key.0, onsets));
                }
            }
            if midi_targets.is_empty() && audio_targets.is_empty() {
                self.set_transport_feedback("Could not delete the selected clips".to_owned());
                return;
            }
            let count = midi_targets.len() + audio_targets.len();
            // Descending sample ranges: removing one range shifts the
            // note indices of later groups, never earlier ones.
            midi_targets.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
            core.begin_undo_transaction("Delete Selected Clips");
            let mut deleted_all = true;
            for (track_id, (first, after)) in &midi_targets {
                if !core.remove_unassigned_midi_notes(*track_id, *first..*after) {
                    deleted_all = false;
                    break;
                }
            }
            if deleted_all {
                for (track_id, clip_id) in &audio_targets {
                    if !core.remove_region(*track_id, *clip_id) {
                        deleted_all = false;
                        break;
                    }
                }
            }
            if !deleted_all {
                self.set_transport_feedback("Could not delete the selected clips".to_owned());
                abort_undo_checked(core, "Delete clips", |msg| {
                    let current = self.transport_feedback.get();
                    self.transport_feedback.set(Some(match current {
                        Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                        None => msg,
                    }));
                });
                self.refresh_arrange_state(core);
                return;
            }
            let ended =
                end_undo_checked(core, "Delete clips", |msg| self.set_transport_feedback(msg));
            self.refresh_arrange_state(core);
            if ended {
                self.selected_clip.set(None);
                self.selected_clips.set(Vec::new());
                self.selected_midi_onsets.set(None);
                self.status.set(format!("{count} CLIPS DELETED"));
            }
            return;
        }
        let (Some(core), Some((track_id, id))) = (&self.core, self.selected_clip.get()) else {
            return;
        };
        let deleted = if id > 0 {
            core.remove_region(track_id, id as u32)
        } else if let Some((first, after)) = self.selected_midi_onsets.get() {
            // The engine can change between polling ticks. Revalidate the
            // selected group so a new note joining it cannot widen this edit.
            let current_tracks = Self::read_arrange_tracks(core);
            let range_matches = current_tracks.iter().any(|track| {
                track.id == track_id
                    && track
                        .clips
                        .iter()
                        .any(|clip| clip.midi_onsets == Some((first, after)))
            });
            range_matches && core.remove_unassigned_midi_notes(track_id, first..after)
        } else {
            false
        };
        if deleted {
            self.selected_clip.set(None);
            self.selected_midi_onsets.set(None);
            self.refresh_arrange_state(core);
            self.status.set("CLIP DELETED".to_owned());
        } else {
            self.refresh_arrange_state(core);
            self.set_transport_feedback("Could not delete the selected clip".to_owned());
        }
    }

    /// Moves the engine playhead to the beat under a canvas x. Seek only:
    /// playback state is untouched, and the next poll republishes the new
    /// playhead position into `playhead_beats`.
    pub(in crate::ameui) fn seek_arrange(&self, x: f64) -> bool {
        let Some(core) = self.core.clone() else {
            return false;
        };
        if self.arrange_geometry.px_per_beat <= 0.0 {
            return false;
        }
        let beat = self
            .arrange_geometry
            .beat_for_x(x as f32)
            .min(self.timeline_end_beats.get());
        core.set_playhead(core.beats_to_samples(f64::from(beat)));
        true
    }

}
