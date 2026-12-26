

impl HirariAmeApp {


    /// Ctrl/Cmd+Alt+Shift+1..0: toggles the numbered panel on the active
    /// workspace (MIXER: sends, control room, VCA, snapshots, channel
    /// controls; MIDI: chords, step seq, MIDI learn, notation, MPE, note
    /// expression, modifiers, chord pads, arpeggiator, sampler; MASTER:
    /// spectrum, control room, VCA, snapshots; PROJECT: systems, MUFU
    /// hub), repainting and reporting "<PANEL> PANEL ON/OFF".
    fn toggle_workspace_panel_keyboard(&self, digit: u32) -> bool {
        let (label, state) = match self.workspace_screen.get().as_str() {
            "MIXER" => match digit {
                1 => ("SENDS", self.show_sends.clone()),
                2 => ("CONTROL ROOM", self.show_control_room.clone()),
                3 => ("VCA", self.show_vca.clone()),
                4 => ("SNAPSHOTS", self.show_snapshots.clone()),
                5 => ("CHANNEL CONTROLS", self.show_native_mixer_controls.clone()),
                _ => return false,
            },
            "MIDI" => match digit {
                1 => ("CHORDS", self.show_chords.clone()),
                2 => ("STEP SEQ", self.show_step_seq.clone()),
                3 => ("MIDI LEARN", self.show_midi.clone()),
                4 => ("NOTATION", self.show_notation.clone()),
                5 => ("MPE", self.show_mpe.clone()),
                6 => ("NOTE EXPR", self.show_note_expr.clone()),
                7 => ("MODIFIERS", self.show_midi_modifiers.clone()),
                8 => ("CHORD PADS", self.show_chord_pads.clone()),
                9 => ("ARPEG", self.show_arpeggiator.clone()),
                10 => ("SMPL", self.show_sampler.clone()),
                _ => return false,
            },
            "MASTER" => match digit {
                1 => ("SPECTRUM", self.show_spectrum.clone()),
                2 => ("CONTROL ROOM", self.show_control_room.clone()),
                3 => ("VCA", self.show_vca.clone()),
                4 => ("SNAPSHOTS", self.show_snapshots.clone()),
                _ => return false,
            },
            "PROJECT" => match digit {
                1 => ("SYSTEMS", self.show_diagnostics.clone()),
                2 => ("MOUFU HUB", self.show_moufu.clone()),
                3 => ("INSIGHTS", self.show_insights.clone()),
                _ => return false,
            },
            _ => return false,
        };
        let next = !state.get();
        state.set(next);
        self.dirty_layout
            .set(self.dirty_layout.get().wrapping_add(1));
        self.status
            .set(format!("{label} PANEL {}", if next { "ON" } else { "OFF" }));
        true
    }

    /// Ctrl/Cmd+Alt+Shift+T in ARRANGE/MIXER: toggles freeze on the
    /// selected track through the existing freeze worker path.
    fn toggle_selected_track_freeze_keyboard(&self) -> bool {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return true;
        }
        self.toggle_track_freeze(selected);
        true
    }

    /// Edit menu / Ctrl+Shift+V: pastes at the original captured position
    /// for the active editor (notes in MIDI, automation points in ARRANGE
    /// AUTO mode, clips otherwise).
    fn paste_at_original_keyboard(&self) -> bool {
        if self.workspace_screen.get() == "MIDI" {
            return self.paste_notes_at_original_keyboard();
        }
        if self.workspace_screen.get() == "ARRANGE" {
            if self.auto_mode.get() {
                return self.paste_auto_points_at_original_keyboard();
            }
            return self.paste_clips_at_original_keyboard();
        }
        false
    }

    /// Ctrl/Cmd+Alt+Shift+M in MIXER: cycles the selected track input
    /// monitor mode AUTO -> IN -> OFF through Core and reports it.
    fn cycle_selected_track_monitor_keyboard(&self) -> bool {
        let selected = self.piano_track.get();
        if selected == 0 {
            self.status.set("No track selected".to_owned());
            return true;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Could not set input monitor".to_owned());
            return false;
        };
        let mode = core.track_input_monitor_mode(selected).unwrap_or(0);
        let next = (mode + 1) % 3;
        if core.set_track_input_monitor_mode(selected, next) {
            let label = match next {
                0 => "AUTO",
                1 => "IN",
                _ => "OFF",
            };
            self.status.set(format!("INPUT MONITOR {label}"));
            true
        } else {
            self.set_transport_feedback("Could not set input monitor".to_owned());
            false
        }
    }

    /// Returns the current tempo events as (beat, bpm, ramp) triples read
    /// from the engine flat stream.
    fn tempo_events_flat(&self) -> Vec<(f64, f64, bool)> {
        self.core
            .as_ref()
            .map(|core| {
                core.get_tempo_events()
                    .chunks_exact(3)
                    .map(|chunk| (chunk[0], chunk[1], chunk[2] != 0.0))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Ctrl/Cmd+Alt+Shift+Left/Right in PROJECT: selects the previous or
    /// next tempo event, seeks the playhead to it and reports
    /// TEMPO EVENT n/m @ beat BPM RAMP/STEP.
    fn navigate_tempo_event_keyboard(&self, direction: i32) -> bool {
        let events = self.tempo_events_flat();
        if events.is_empty() {
            self.status.set("NO TEMPO EVENTS".to_owned());
            return true;
        }
        let current = self.tempo_event_selected.get() as i32;
        let next = (current + direction).clamp(0, events.len() as i32 - 1);
        self.tempo_event_selected.set(next as u32);
        let (beat, bpm, ramp) = events[next as usize];
        if let Some(core) = &self.core {
            core.set_playhead(core.beats_to_samples(beat.max(0.0)));
        }
        self.playhead_beats.set(beat);
        self.status.set(format!(
            "TEMPO EVENT {}/{} @ {beat:.2} BEATS {bpm:.1} BPM {}",
            next + 1,
            events.len(),
            if ramp { "RAMP" } else { "STEP" }
        ));
        true
    }

    /// Ctrl/Cmd+Alt+Shift+E in PROJECT: adds a tempo event at the playhead
    /// with the current tempo and ramp priming mode, selects it and
    /// reports TEMPO EVENT ADDED.
    fn add_tempo_event_at_playhead_keyboard(&self) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("Add tempo event FAILED".to_owned());
            return false;
        };
        let beat = self.playhead_beats.get().max(0.0);
        let bpm = f64::from(self.tempo.get());
        let ramp = self.tempo_event_ramp.get();
        if core.set_tempo_event(beat, bpm, ramp) {
            let events = self.tempo_events_flat();
            if let Some(index) = events
                .iter()
                .position(|(event_beat, _, _)| (event_beat - beat).abs() < 0.01)
            {
                self.tempo_event_selected.set(index as u32);
            }
            self.status.set(format!(
                "TEMPO EVENT ADDED @ {beat:.2} BEATS {bpm:.1} BPM {}",
                if ramp { "RAMP" } else { "STEP" }
            ));
            true
        } else {
            self.set_transport_feedback("Add tempo event FAILED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+Backspace in PROJECT: deletes the selected
    /// tempo event (the base event at beat 0 is refused), clamping the
    /// selection to the remaining events and reporting TEMPO EVENT DELETED.
    fn delete_selected_tempo_event_keyboard(&self) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("Delete tempo event FAILED".to_owned());
            return false;
        };
        let events = self.tempo_events_flat();
        let Some((beat, _, _)) = events
            .get(self.tempo_event_selected.get() as usize)
            .copied()
        else {
            self.set_transport_feedback("No tempo event selected".to_owned());
            return false;
        };
        if beat <= 0.0 {
            self.set_transport_feedback("Cannot delete base tempo event".to_owned());
            return false;
        }
        if core.remove_tempo_event(beat) {
            let remaining = events.len().saturating_sub(1);
            let selected = self.tempo_event_selected.get();
            if remaining == 0 {
                self.tempo_event_selected.set(0);
            } else if selected as usize >= remaining {
                self.tempo_event_selected.set((remaining - 1) as u32);
            }
            self.status
                .set(format!("TEMPO EVENT DELETED @ {beat:.2} BEATS"));
            true
        } else {
            self.set_transport_feedback("Delete tempo event FAILED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+R in PROJECT: flips the selected tempo event
    /// between RAMP and STEP (or primes the mode for new events when none
    /// is selected) through the tempo card helper.
    fn toggle_selected_tempo_event_ramp_keyboard(&self) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("Tempo event ramp FAILED".to_owned());
            return false;
        };
        crate::ameui::cards::tempo_card::apply_ramp_toggle(
            core,
            &self.tempo_event_selected,
            &self.tempo_event_ramp,
            &self.status,
        );
        true
    }

    /// Ctrl/Cmd+Alt+Shift+[ / ] in PROJECT: steps the active time signature
    /// numerator at the bar-snapped playhead.
    fn nudge_time_signature_keyboard(&self, delta: i32) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("TS EDIT FAILED".to_owned());
            return false;
        };
        crate::ameui::cards::tempo_card::time_signature_numerator_keyboard(
            core,
            f64::from(self.playhead_beats.get()),
            delta,
            &self.status,
        )
    }

    /// Ctrl/Cmd+Alt+Shift+/ in PROJECT: cycles the active time signature
    /// denominator at the bar-snapped playhead.
    fn cycle_time_signature_denominator_keyboard(&self) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("TS EDIT FAILED".to_owned());
            return false;
        };
        crate::ameui::cards::tempo_card::time_signature_denominator_keyboard(
            core,
            f64::from(self.playhead_beats.get()),
            &self.status,
        )
    }

    /// Ctrl/Cmd+Alt+Shift+X in PROJECT: removes the time signature event at
    /// the bar-snapped playhead.
    fn delete_time_signature_keyboard(&self) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("TS EDIT FAILED".to_owned());
            return false;
        };
        crate::ameui::cards::tempo_card::delete_time_signature_keyboard(
            core,
            f64::from(self.playhead_beats.get()),
            &self.status,
        )
    }

    /// Ctrl/Cmd+Alt+Shift+PageUp/PageDown in PROJECT: seeks to the
    /// previous or next time signature event and reports it.
    fn navigate_time_signature_event_keyboard(&self, direction: i32) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("TS NAV FAILED".to_owned());
            return false;
        };
        let events = crate::ui_shared::arrange_model::valid_time_signatures(
            &core.get_time_signature_events(),
        );
        if events.is_empty() {
            self.status.set("NO TIME SIGNATURE EVENTS".to_owned());
            return true;
        }
        let playhead = f64::from(self.playhead_beats.get());
        let target = if direction > 0 {
            events.iter().find(|(beat, _, _)| *beat > playhead + 0.05)
        } else {
            events
                .iter()
                .rev()
                .find(|(beat, _, _)| *beat < playhead - 0.05)
        };
        let Some(&(beat, numerator, denominator)) = target else {
            self.status.set(
                if direction > 0 {
                    "NO NEXT TIME SIGNATURE"
                } else {
                    "NO PREVIOUS TIME SIGNATURE"
                }
                .to_owned(),
            );
            return true;
        };
        core.set_playhead(core.beats_to_samples(beat.max(0.0)));
        self.playhead_beats.set(beat);
        self.status
            .set(format!("TS {numerator}/{denominator} @ BAR {beat:.1}"));
        true
    }

    /// Ctrl/Cmd+Alt+Shift+PageUp/PageDown in ARRANGE (outside automation):
    /// adjusts every selected unlocked audio clip warp ratio by +/-0.05
    /// within 0.5..2.0 in one undo transaction.
    fn adjust_selected_clip_warp_keyboard(&self, direction: f32) -> bool {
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
        let mut plans: Vec<(u32, u32, f64)> = Vec::new();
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
            let current = clip.warp_ratio.clamp(0.5, 2.0);
            let next =
                (((current + f64::from(direction) * 0.05) * 100.0).round() / 100.0).clamp(0.5, 2.0);
            if (next - current).abs() < 1.0e-4 {
                at_limit += 1;
                continue;
            }
            plans.push((*track_id, clip.id as u32, next));
        }
        if plans.is_empty() {
            if at_limit > 0 {
                let limit = if direction > 0.0 {
                    "MAXIMUM"
                } else {
                    "MINIMUM"
                };
                self.status.set(if at_limit == 1 && effective.len() == 1 {
                    format!("CLIP WARP AT {limit}")
                } else {
                    format!("{at_limit} CLIPS WARP AT {limit}")
                });
            } else if skipped > 0 {
                self.set_transport_feedback("Clip warp supports audio clips".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        let Some(core) = &self.core else { return false };
        core.begin_undo_transaction("Adjust Clip Warp");
        for (track_id, clip_id, next) in &plans {
            if !core.set_region_warp_ratio(*track_id, *clip_id, *next) {
                abort_undo_checked(core, "Adjust clip warp", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(core);
                self.set_transport_feedback("CLIP WARP CHANGE REJECTED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(core, "Adjust clip warp", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(core);
        if ended {
            let mut message = if plans.len() == 1 && effective.len() == 1 {
                format!("CLIP WARP {:.2}x", plans[0].2)
            } else {
                format!("{} CLIPS WARP ADJUSTED", plans.len())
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

    /// Ctrl/Cmd+Alt+Shift+Q in ARRANGE (non-automation): snaps every
    /// selected unlocked clip start beat to the nearest current snap grid
    /// line inside one Quantize Clips undo transaction.
    fn quantize_selected_clips_to_grid_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            self.set_transport_feedback("No clip selected".to_owned());
            return false;
        }
        let Some(core) = self.core.clone() else {
            self.set_transport_feedback("Quantize clips FAILED".to_owned());
            return false;
        };
        let step = self.clipboard_snap_step();
        let tracks = self.tracks.get();
        let mut plans: Vec<(u32, i32, bool, Option<(u64, u64)>, f64, f64, f64)> = Vec::new();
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
            let target = f64::from(
                crate::ui_shared::arrange_model::snap_beats(current as f32, step).max(0.0),
            );
            let delta = target - current;
            if delta.abs() < 1.0e-5 {
                already += 1;
                continue;
            }
            plans.push((
                *track_id,
                *clip_id,
                clip.midi,
                clip.midi_onsets,
                target,
                delta,
                current,
            ));
        }
        if plans.is_empty() {
            if already > 0 {
                self.status.set(if already == 1 {
                    "CLIP ALREADY QUANTIZED".to_owned()
                } else {
                    format!("{already} CLIPS ALREADY QUANTIZED")
                });
            } else if locked > 0 {
                self.set_transport_feedback("Selected clips are locked".to_owned());
            } else {
                self.set_transport_feedback("No clip selected".to_owned());
            }
            return true;
        }
        core.begin_undo_transaction("Quantize Clips");
        for (track_id, clip_id, midi, onsets, target, delta, _) in &plans {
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
                abort_undo_checked(&core, "Quantize clips", |msg| {
                    self.set_transport_feedback(msg)
                });
                self.refresh_arrange_state(&core);
                self.set_transport_feedback("Quantize clips FAILED".to_owned());
                return false;
            }
        }
        let ended = end_undo_checked(&core, "Quantize clips", |msg| {
            self.set_transport_feedback(msg)
        });
        self.refresh_arrange_state(&core);
        if ended {
            self.status.set(if plans.len() == 1 {
                format!("CLIP QUANTIZED TO {:.2} BEATS", plans[0].4)
            } else {
                format!("{} CLIPS QUANTIZED TO GRID", plans.len())
            });
        }
        ended
    }

    /// Ctrl/Cmd+Alt+Shift+Q in ARRANGE automation mode: snaps every
    /// selected automation point beat to the nearest current snap grid
    /// line, replacing unselected colliding points, inside one Quantize
    /// Automation Points undo transaction.
    fn quantize_selected_auto_points_to_grid_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = effective_auto_points(self.auto_point.get(), &self.auto_points.get());
        if effective.is_empty() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Automation edit FAILED".to_owned());
            return false;
        };
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return false;
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let mut points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
            0 => track.volume_automation.clone(),
            1 => track.pan_automation.clone(),
            lane_index => {
                let Some(lane_data) = track.plugin_automation.get((lane_index - 2) as usize) else {
                    self.set_transport_feedback("No automation lane selected".to_owned());
                    return false;
                };
                plugin_lane = Some((lane_data.plugin_index, lane_data.parameter_id));
                lane_data.points.clone()
            }
        };
        if effective.iter().any(|index| *index >= points.len()) {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let step = self.clipboard_snap_step();
        let target_for =
            |beat: f32| crate::ui_shared::arrange_model::snap_beats(beat, step).max(0.0);
        let moved_count = effective
            .iter()
            .filter(|index| {
                (target_for(points[**index].beat) - points[**index].beat).abs() > 1.0e-5
            })
            .count();
        if moved_count == 0 {
            self.status.set(if effective.len() == 1 {
                "AUTOMATION POINT ALREADY QUANTIZED".to_owned()
            } else {
                format!("{} AUTOMATION POINTS ALREADY QUANTIZED", effective.len())
            });
            return true;
        }
        let target_beats: Vec<f32> = effective
            .iter()
            .map(|index| target_for(points[*index].beat))
            .collect();
        let mut kept: Vec<crate::ui_shared::arrange_model::AutomationPoint> = Vec::new();
        let mut moved: Vec<crate::ui_shared::arrange_model::AutomationPoint> = Vec::new();
        for (index, point) in points.iter().enumerate() {
            if effective.contains(&index) {
                let mut next = point.clone();
                next.beat = target_for(next.beat);
                moved.push(next);
            } else if target_beats
                .iter()
                .any(|beat| (point.beat - *beat).abs() < 1.0e-3)
            {
                continue;
            } else {
                kept.push(point.clone());
            }
        }
        let expected: Vec<(f32, f32)> = moved
            .iter()
            .map(|point| (point.beat, point.value))
            .collect();
        let moved_total = moved.len();
        kept.extend(moved);
        points = kept;
        points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Quantize Automation Points");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Quantize automation points", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            if ended {
                let refreshed = self.tracks.get();
                let lane_points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = refreshed
                    .iter()
                    .find(|track| track.id == track_id)
                    .map(|track| match lane {
                        0 => track.volume_automation.clone(),
                        1 => track.pan_automation.clone(),
                        lane_index => track
                            .plugin_automation
                            .get((lane_index - 2) as usize)
                            .map(|lane_data| lane_data.points.clone())
                            .unwrap_or_default(),
                    })
                    .unwrap_or_default();
                let mut located: Vec<usize> = Vec::new();
                for (beat, value) in &expected {
                    if let Some(index) = lane_points.iter().position(|point| {
                        (point.beat - beat).abs() < 0.02 && (point.value - value).abs() < 1.0e-4
                    }) {
                        if !located.contains(&index) {
                            located.push(index);
                        }
                    }
                }
                if let Some(primary) = located.first().copied() {
                    self.auto_point.set(Some(primary));
                    self.auto_points
                        .set(located.iter().skip(1).copied().collect());
                }
                self.status.set(if moved_total == 1 {
                    "AUTOMATION POINT QUANTIZED".to_owned()
                } else {
                    format!("{moved_total} AUTOMATION POINTS QUANTIZED")
                });
            }
            true
        } else {
            abort_undo_checked(core, "Quantize automation points", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+= / - in PROJECT: nudges the project tempo or
    /// selected tempo event by +/-1 BPM through the tempo card step
    /// helper and syncs the displayed base tempo.
    fn nudge_tempo_keyboard(&self, delta: f64) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("Set tempo FAILED".to_owned());
            return false;
        };
        let before_status = self.status.get();
        crate::ameui::cards::tempo_card::apply_tempo_step(
            core,
            &self.tempo_event_selected,
            &self.tempo,
            delta,
            &self.status,
        );
        let synced = core.get_tempo();
        self.tempo.set(synced);
        if self.status.get() == before_status {
            self.status.set(format!("TEMPO {synced:.1} BPM"));
        }
        true
    }

    /// Ctrl/Cmd+Alt+Shift+K / L in PROJECT: cycles the project key root
    /// or scale through the tempo card tonal helper.
    fn cycle_tonal_key_keyboard(&self, scale: bool) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("Set tonal scale FAILED".to_owned());
            return false;
        };
        let root = if scale {
            core.tonal_root().rem_euclid(12)
        } else {
            (core.tonal_root().rem_euclid(12) + 1) % 12
        };
        let scale_type = if scale {
            (core.tonal_scale_type().min(10) + 1) % 11
        } else {
            core.tonal_scale_type().min(10)
        };
        crate::ameui::cards::tempo_card::apply_tonal_scale(core, root, scale_type, &self.status)
    }

    /// Ctrl/Cmd+Alt+Shift+A in ARRANGE: cycles the active automation
    /// lane through VOL, PAN and every persisted plugin-parameter lane.
    fn cycle_auto_lane_keyboard(&self) {
        let count = self
            .tracks
            .get()
            .iter()
            .map(|track| 2 + track.plugin_automation.len())
            .max()
            .unwrap_or(2) as u32;
        let next = (self.auto_lane.get() + 1) % count.max(2);
        self.auto_lane.set(next);
        let name = match next {
            0 => "VOL".to_owned(),
            1 => "PAN".to_owned(),
            lane => format!("PL{}", lane - 2),
        };
        self.status.set(format!("AUTOMATION LANE {name}"));
        self.dirty_layout
            .set(self.dirty_layout.get().wrapping_add(1));
    }
}
