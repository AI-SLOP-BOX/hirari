

impl HirariAmeApp {


    /// Arrange menu / context clip reset: clears both fade handles
    /// (audio clips only) as one undo transaction.
    /// Ctrl/Cmd+Alt+Shift+H / Arrange menu: moves every selected
    /// unlocked clip as one group so the earliest selected start lands on
    /// the snapped playhead (relative offsets preserved), inside one Move
    /// Clips to Playhead undo transaction.
    fn move_selected_clips_to_playhead_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Move to playhead FAILED".to_owned());
            return false;
        };
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let tracks = self.tracks.get();
        let min_start = effective
            .iter()
            .filter_map(|(track_id, clip_id)| {
                tracks
                    .iter()
                    .find(|track| track.id == *track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
            })
            .map(|clip| f64::from(clip.start_beat))
            .fold(f64::INFINITY, f64::min);
        if !min_start.is_finite() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let origin = self.clipboard_snapped_playhead();
        let delta = origin - min_start;
        let multi = effective.len() > 1;
        let mut plans: Vec<(u32, i32, bool, Option<(u64, u64)>, f64, f64)> = Vec::new();
        let mut locked = 0usize;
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
                locked += 1;
                continue;
            }
            let current = f64::from(clip.start_beat);
            let target = (current + delta).max(0.0);
            let actual_delta = target - current;
            if actual_delta.abs() < 1.0e-6 {
                already += 1;
                continue;
            }
            plans.push((
                *track_id,
                *clip_id,
                clip.midi,
                clip.midi_onsets,
                target,
                actual_delta,
            ));
        }
        if plans.is_empty() {
            if already > 0 {
                self.status.set(if multi {
                    format!("{already} CLIPS ALREADY AT PLAYHEAD")
                } else {
                    "CLIP ALREADY AT PLAYHEAD".to_owned()
                });
            } else if locked > 0 {
                self.set_transport_feedback("Selected clips are locked".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        core.begin_undo_transaction("Move Clips to Playhead");
        let mut moved = 0usize;
        for (track_id, clip_id, midi, onsets, target, actual_delta) in &plans {
            let ok = if *midi {
                if let Some((first, after)) = onsets {
                    core.reposition_midi_notes(*track_id, *first..*after, *actual_delta, false)
                        .is_some()
                } else {
                    false
                }
            } else {
                core.move_region(*track_id, *clip_id as u32, *target)
            };
            if !ok {
                abort_undo_checked(&core, "Move clips to playhead", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(&core);
                self.set_transport_feedback("Move to playhead FAILED".to_owned());
                return false;
            }
            moved += 1;
        }
        let ended = end_undo_checked(&core, "Move clips to playhead", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(&core);
        if ended {
            self.status.set(if plans.len() == 1 {
                format!("CLIP MOVED TO PLAYHEAD @ {origin:.2} BEATS")
            } else {
                format!("{moved} CLIPS MOVED TO PLAYHEAD @ {origin:.2} BEATS")
            });
        }
        ended
    }

    /// Alt+Shift+Left/Right in ARRANGE (outside automation mode): slips
    /// every selected unlocked audio clip source window by one snap step
    /// in the given direction inside one Slip Selected Clips undo
    /// transaction while the timeline placement stays fixed.
    fn slip_selected_clips_keyboard(&self, direction: f32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Clip slip FAILED".to_owned());
            return false;
        };
        let step = self.clipboard_snap_step() * direction;
        let magnitude = core.beats_to_samples(f64::from(step.abs())) as f64;
        let delta_samples = if step < 0.0 { -magnitude } else { magnitude };
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32)> = Vec::new();
        let mut skipped = 0usize;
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
            plans.push((*track_id, clip.id as u32));
        }
        if plans.is_empty() {
            self.set_transport_feedback(
                if skipped > 0 {
                    "Clip slip supports unlocked audio clips"
                } else {
                    "No clip selected"
                }
                .to_owned(),
            );
            return false;
        }
        core.begin_undo_transaction("Slip Selected Clips");
        for (track_id, clip_id) in &plans {
            if !core.slip_region(*track_id, *clip_id, delta_samples) {
                abort_undo_checked(core, "Clip slip", |msg| self.set_transport_feedback(msg));
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP SLIP REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Clip slip", |msg| self.set_transport_feedback(msg));
        self.refresh_arrange_state(core);
        if ended {
            let mut message = if plans.len() == 1 && effective.len() == 1 {
                format!("CLIP SLIPPED {step:+.2} BEATS")
            } else {
                format!("{} CLIPS SLIPPED {:+.2} BEATS", plans.len(), step)
            };
            if skipped > 0 {
                message.push_str(&format!(" · {skipped} SKIPPED"));
            }
            self.status.set(message);
        }
        ended
    }

    /// ARRANGE [ / ] (fade in) and Shift+[ / Shift+] (fade out): adjusts
    /// the chosen fade edge of every selected unlocked audio clip by
    /// +/-0.05 as a fraction of clip length (clamped 0..1) inside one
    /// Adjust Clip Fades undo transaction, reporting the single clip
    /// percentage or the multi-clip adjusted count.
    fn adjust_selected_clip_fades_action(&self, fade_in: bool, delta: f32) -> bool {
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
        let mut plans: Vec<(u32, u32, f32, f32, u32)> = Vec::new();
        let mut skipped = 0usize;
        let mut at_limit = 0usize;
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
            let current = if fade_in { clip.fade_in } else { clip.fade_out };
            let next = (current + delta).clamp(0.0, 1.0);
            if (next - current).abs() < 1.0e-5 {
                let at_edge = if delta > 0.0 {
                    next >= 1.0 - 1.0e-5
                } else {
                    next <= 1.0e-5
                };
                if at_edge {
                    at_limit += 1;
                }
                continue;
            }
            let (new_in, new_out) = if fade_in {
                (next, clip.fade_out)
            } else {
                (clip.fade_in, next)
            };
            plans.push((
                *track_id,
                clip.id as u32,
                new_in,
                new_out,
                (next * 100.0).round() as u32,
            ));
        }
        let edge = if fade_in { "IN" } else { "OUT" };
        if plans.is_empty() {
            if at_limit > 0 {
                let limit = if delta > 0.0 { "MAXIMUM" } else { "MINIMUM" };
                self.status.set(if at_limit == 1 && effective.len() == 1 {
                    format!("CLIP FADE {edge} AT {limit}")
                } else {
                    format!("{at_limit} CLIPS FADE {edge} AT {limit}")
                });
            } else if skipped > 0 {
                self.set_transport_feedback("Clip fades support audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Adjust Clip Fades");
        for (track_id, clip_id, new_in, new_out, _) in &plans {
            if !core.set_region_fades(*track_id, *clip_id, *new_in, *new_out) {
                abort_undo_checked(core, "Adjust clip fades", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP FADE CHANGE REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Adjust clip fades", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            let mut message = if plans.len() == 1 && effective.len() == 1 {
                format!("CLIP FADE {edge} {}%", plans[0].4)
            } else {
                format!("{} CLIPS FADE {edge} ADJUSTED", plans.len())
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

    /// Arrange menu: sets the selected audio clips' fade in to the playhead
    /// offset from each clip start (or fade out from the playhead to each
    /// clip end) inside one undo transaction. Clips not containing the
    /// playhead are reported when none can be edited.
    fn set_selected_clip_fade_at_playhead_action(&self, fade_in: bool) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let playhead = f64::from(self.playhead_beats.get());
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, u32, f32, f32, u32)> = Vec::new();
        let mut skipped = 0usize;
        let mut outside = 0usize;
        let mut unchanged = 0usize;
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
            let length = f64::from(clip.length_beats.max(0.0));
            if length <= 1.0e-4 || playhead < start - 1.0e-4 || playhead > start + length + 1.0e-4 {
                outside += 1;
                continue;
            }
            let offset = (playhead - start).clamp(0.0, length);
            let next = if fade_in {
                (offset / length).clamp(0.0, 1.0)
            } else {
                ((length - offset) / length).clamp(0.0, 1.0)
            } as f32;
            let current = if fade_in { clip.fade_in } else { clip.fade_out };
            if (next - current).abs() < 1.0e-4 {
                unchanged += 1;
                continue;
            }
            let (new_in, new_out) = if fade_in {
                (next, clip.fade_out)
            } else {
                (clip.fade_in, next)
            };
            plans.push((
                *track_id,
                clip.id as u32,
                new_in,
                new_out,
                (next * 100.0).round() as u32,
            ));
        }
        let edge = if fade_in { "IN" } else { "OUT" };
        let preposition = if fade_in { "TO" } else { "FROM" };
        if plans.is_empty() {
            if unchanged > 0 {
                self.status.set(if unchanged == 1 && effective.len() == 1 {
                    format!("CLIP FADE {edge} AT PLAYHEAD")
                } else {
                    format!("{unchanged} CLIPS FADE {edge} AT PLAYHEAD")
                });
            } else if outside > 0 {
                self.set_transport_feedback("Playhead is outside selected clips".to_owned());
            } else if skipped > 0 {
                self.set_transport_feedback("Clip fades support audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction(if fade_in {
            "Set Fade In to Playhead"
        } else {
            "Set Fade Out from Playhead"
        });
        for (track_id, clip_id, new_in, new_out, _) in &plans {
            if !core.set_region_fades(*track_id, *clip_id, *new_in, *new_out) {
                abort_undo_checked(core, "Clip fade at playhead", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP FADE CHANGE REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Clip fade at playhead", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            let mut message = if plans.len() == 1 && effective.len() == 1 {
                format!("CLIP FADE {edge} {}% {preposition} PLAYHEAD", plans[0].4)
            } else {
                format!(
                    "{} CLIPS FADE {edge} SET {preposition} PLAYHEAD",
                    plans.len()
                )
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

    fn reset_selected_clip_fades_action(&self) -> bool {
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
            if clip.fade_in.abs() < 1.0e-5 && clip.fade_out.abs() < 1.0e-5 {
                already += 1;
                continue;
            }
            plans.push((*track_id, clip.id as u32));
        }
        if plans.is_empty() {
            if already > 0 {
                self.status.set(if already == 1 {
                    "CLIP FADES ALREADY CLEAR".to_owned()
                } else {
                    format!("{already} CLIPS FADES ALREADY CLEAR")
                });
            } else if skipped > 0 {
                self.set_transport_feedback("Clip fades support audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Reset Clip Fades");
        for (track_id, clip_id) in &plans {
            if !core.set_region_fades(*track_id, *clip_id, 0.0, 0.0) {
                let _ = core.abort_undo_transaction();
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP FADES RESET REJECTED".to_owned());
                return false;
            }
        }
        let _ = core.end_undo_transaction();
        self.refresh_arrange_state(core);
        let mut message = if plans.len() == 1 && effective.len() == 1 {
            "CLIP FADES RESET".to_owned()
        } else {
            format!("{} CLIPS FADES RESET", plans.len())
        };
        if skipped > 0 {
            message.push_str(&format!(" · {skipped} SKIPPED"));
        }
        self.status.set(message);
        true
    }

    /// Arrange menu / context clip loop: cycles 1 -> 2 -> 4 -> 1 for
    /// audio clips as one undo transaction.
    fn cycle_selected_clip_loop_action(&self) -> bool {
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
        let mut plans: Vec<(u32, u32, u32)> = Vec::new();
        let mut skipped = 0usize;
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
            let next = match clip.loop_count {
                0 | 1 => 2,
                2 => 4,
                _ => 1,
            };
            plans.push((*track_id, clip.id as u32, next));
        }
        if plans.is_empty() {
            self.set_transport_feedback(
                if skipped > 0 {
                    "Selected clips are locked or not audio"
                } else {
                    "No clip selected"
                }
                .to_owned(),
            );
            return false;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Cycle Clip Loop");
        for (track_id, clip_id, next) in &plans {
            if !core.set_region_loop_count(*track_id, *clip_id, *next) {
                abort_undo_checked(core, "Cycle clip loop", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP LOOP CHANGE REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Cycle clip loop", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            let mut message = if plans.len() == 1 {
                format!("CLIP LOOP {}×", plans[0].2)
            } else {
                format!("{} CLIPS LOOP CYCLED", plans.len())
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

    fn adjust_selected_clip_gain_action(&self, delta: f32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let mut targets: Vec<(u32, i32, f32)> = Vec::new();
        let mut locked_count = 0usize;
        let mut at_limit: Vec<f32> = Vec::new();
        self.tracks.with(|tracks| {
            for (track_id, clip_id) in &effective {
                let Some(clip) = tracks
                    .iter()
                    .find(|track| track.id == *track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                else {
                    continue;
                };
                if clip.locked {
                    locked_count += 1;
                    continue;
                }
                let target = (clip.gain + delta).clamp(0.0, 2.0);
                if (target - clip.gain).abs() < 1.0e-5 {
                    at_limit.push(target);
                } else {
                    targets.push((*track_id, *clip_id, target));
                }
            }
        });
        if targets.is_empty() {
            if !at_limit.is_empty() {
                self.status.set(if at_limit.len() == 1 {
                    if delta > 0.0 {
                        "CLIP GAIN AT MAXIMUM"
                    } else {
                        "CLIP GAIN AT MINIMUM"
                    }
                    .to_owned()
                } else if delta > 0.0 {
                    format!("{} CLIPS GAIN AT MAXIMUM", at_limit.len())
                } else {
                    format!("{} CLIPS GAIN AT MINIMUM", at_limit.len())
                });
            } else if locked_count > 0 {
                self.set_transport_feedback("Selected clips are locked".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Adjust Clip Gain");
        let mut applied = 0usize;
        let mut last_db = "±0.0".to_owned();
        for (track_id, clip_id, target) in &targets {
            if !core.set_region_gain(*track_id, *clip_id as u32, *target) {
                let _ = core.abort_undo_transaction();
                self.set_transport_feedback("CLIP GAIN CHANGE REJECTED".to_owned());
                return false;
            }
            applied += 1;
            last_db = if *target <= 0.001 {
                "−∞".to_owned()
            } else {
                format!("{:+.1}", 20.0 * target.log10())
            };
        }
        let _ = core.end_undo_transaction();
        self.refresh_arrange_state(core);
        if applied == 1 && effective.len() == 1 {
            self.status.set(format!("CLIP GAIN {last_db} dB"));
        } else {
            self.status.set(format!("{applied} CLIPS GAIN ADJUSTED"));
        }
        true
    }

    /// Arrange menu / context clip pitch: shifts the selected audio
    /// clip's pitch by `delta` semitones as one undo transaction, or
    /// resets it to 0 when `delta` is None.
    fn adjust_selected_clip_pitch_action(&self, delta: Option<f32>) -> bool {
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
        let mut plans: Vec<(u32, u32, f32)> = Vec::new();
        let mut skipped = 0usize;
        let mut unchanged = 0usize;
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
            let target = match delta {
                Some(delta) => clip.pitch_semitones + delta,
                None => 0.0,
            };
            if (target - clip.pitch_semitones).abs() < 1.0e-4 {
                unchanged += 1;
                continue;
            }
            plans.push((*track_id, clip.id as u32, target));
        }
        if plans.is_empty() {
            if unchanged > 0 {
                let pitch = match delta {
                    Some(delta) => tracks
                        .iter()
                        .find(|track| track.id == effective[0].0)
                        .and_then(|track| track.clips.iter().find(|clip| clip.id == effective[0].1))
                        .map(|clip| clip.pitch_semitones + delta)
                        .unwrap_or(0.0),
                    None => 0.0,
                };
                self.status.set(if unchanged == 1 {
                    format!("CLIP PITCH {pitch:+.1} st")
                } else {
                    format!("{unchanged} CLIPS PITCH {pitch:+.1} st")
                });
            } else if skipped > 0 {
                self.set_transport_feedback("Clip pitch supports audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Adjust Clip Pitch");
        for (track_id, clip_id, target) in &plans {
            if !core.set_region_pitch_semitones(*track_id, *clip_id, *target) {
                let _ = core.abort_undo_transaction();
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP PITCH CHANGE REJECTED".to_owned());
                return false;
            }
        }
        let _ = core.end_undo_transaction();
        self.refresh_arrange_state(core);
        let mut message = if plans.len() == 1 && effective.len() == 1 {
            format!("CLIP PITCH {:+.1} st", plans[0].2)
        } else {
            format!("{} CLIPS PITCH ADJUSTED", plans.len())
        };
        if skipped > 0 {
            message.push_str(&format!(" · {skipped} SKIPPED"));
        }
        self.status.set(message);
        true
    }
}
