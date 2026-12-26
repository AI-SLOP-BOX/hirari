

impl HirariAmeApp {


    /// Ctrl/Cmd+Alt+Shift+M in ARRANGE automation mode: moves the
    /// selected automation points as one group so the earliest point lands
    /// on the snapped playhead, replacing unselected points that collide
    /// with moved targets inside one Move Automation Points undo step.
    fn move_selected_auto_points_to_playhead_keyboard(&self) -> bool {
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
        let min_beat = effective
            .iter()
            .map(|index| points[*index].beat)
            .fold(f32::INFINITY, f32::min);
        if !min_beat.is_finite() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let origin = self.clipboard_snapped_playhead() as f32;
        let delta = origin - min_beat;
        if delta.abs() < 1.0e-5 {
            self.status.set(if effective.len() == 1 {
                "AUTOMATION POINT ALREADY AT PLAYHEAD".to_owned()
            } else {
                format!("{} AUTOMATION POINTS ALREADY AT PLAYHEAD", effective.len())
            });
            return true;
        }
        let target_beats: Vec<f32> = effective
            .iter()
            .map(|index| (points[*index].beat + delta).max(0.0))
            .collect();
        let mut kept: Vec<crate::ui_shared::arrange_model::AutomationPoint> = Vec::new();
        let mut moved: Vec<crate::ui_shared::arrange_model::AutomationPoint> = Vec::new();
        for (index, point) in points.iter().enumerate() {
            if effective.contains(&index) {
                let mut next = point.clone();
                next.beat = (next.beat + delta).max(0.0);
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
        let moved_count = moved.len();
        kept.extend(moved);
        points = kept;
        points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Move Automation Points to Playhead");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Move automation points", |msg| {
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
                self.status.set(if moved_count == 1 {
                    format!("AUTOMATION POINT MOVED TO PLAYHEAD @ {origin:.2} BEATS")
                } else {
                    format!("{moved_count} AUTOMATION POINTS MOVED TO PLAYHEAD @ {origin:.2} BEATS")
                });
            }
            true
        } else {
            abort_undo_checked(core, "Move automation points", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            false
        }
    }

    fn insert_auto_points_at_base_keyboard(
        &self,
        base: f64,
        entries: &[AutoClipboardPoint],
    ) -> usize {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return 0;
        }
        if entries.is_empty() {
            return 0;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Automation edit FAILED".to_owned());
            return 0;
        };
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return 0;
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let mut points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
            0 => track.volume_automation.clone(),
            1 => track.pan_automation.clone(),
            lane_index => {
                let Some(lane_data) = track.plugin_automation.get((lane_index - 2) as usize) else {
                    self.set_transport_feedback("No automation lane selected".to_owned());
                    return 0;
                };
                plugin_lane = Some((lane_data.plugin_index, lane_data.parameter_id));
                lane_data.points.clone()
            }
        };
        let (lower, upper) = match lane {
            0 => (0.0_f32, 2.0_f32),
            1 => (-1.0_f32, 1.0_f32),
            _ => (0.0_f32, 1.0_f32),
        };
        let mut pasted_beats: Vec<f32> = Vec::new();
        for entry in entries.iter().take(512) {
            let beat = (base + f64::from(entry.offset_beats)) as f32;
            let value = entry.value.clamp(lower, upper);
            if let Some(existing) = points
                .iter_mut()
                .find(|point| (point.beat - beat).abs() < 1.0e-3)
            {
                existing.value = value;
                existing.curve = entry.curve;
            } else {
                points.push(crate::ui_shared::arrange_model::AutomationPoint {
                    beat,
                    value,
                    curve: entry.curve,
                });
            }
            pasted_beats.push(beat);
        }
        let count = pasted_beats.len();
        points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Paste Automation");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Paste automation", |msg| {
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
                for beat in &pasted_beats {
                    if let Some(index) = lane_points
                        .iter()
                        .position(|point| (point.beat - beat).abs() < 0.02)
                    {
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
                count
            } else {
                0
            }
        } else {
            abort_undo_checked(core, "Paste automation", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            0
        }
    }

    /// Copies then deletes the effective automation selection (the
    /// delete path commits the single undo transaction).
    fn cut_selected_auto_points_keyboard(&self) -> bool {
        if !self.copy_selected_auto_points_keyboard() {
            return false;
        }
        let count = self.auto_clipboard.get().len();
        self.delete_selected_auto_point_keyboard();
        if self.auto_point.get().is_none() && self.auto_points.get().is_empty() {
            self.status.set(format!("{count} AUTOMATION POINTS CUT"));
            true
        } else {
            false
        }
    }

    /// Selects every automation point on the active lane (Ctrl/Cmd+A in
    /// automation mode).
    fn select_all_auto_points_keyboard(&self) -> bool {
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.status.set("NO AUTOMATION LANE SELECTED".to_owned());
            return false;
        };
        let points_len = match lane {
            0 => track.volume_automation.len(),
            1 => track.pan_automation.len(),
            lane_index => match track.plugin_automation.get((lane_index - 2) as usize) {
                Some(lane_data) => lane_data.points.len(),
                None => {
                    self.status.set("NO AUTOMATION LANE SELECTED".to_owned());
                    return false;
                }
            },
        };
        if points_len == 0 {
            self.auto_point.set(None);
            self.auto_points.set(Vec::new());
            self.status.set("NO AUTOMATION POINTS".to_owned());
            return true;
        }
        self.auto_point.set(Some(0));
        self.auto_points.set((1..points_len).collect());
        self.status
            .set(format!("{points_len} AUTOMATION POINTS SELECTED"));
        true
    }

    /// Ctrl/Cmd+Alt+Shift+L in ARRANGE automation mode / Arrange menu:
    /// clears every point on the active automation lane in one undo
    /// transaction (shares the toolbar lane clear).
    fn clear_auto_lane_keyboard(&self) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("Automation edit FAILED".to_owned());
            return false;
        };
        let cleared = HirariAmeApp::clear_active_auto_lane(
            core,
            &self.tracks,
            &self.auto_point,
            &self.auto_points,
            &self.auto_track,
            &self.auto_lane,
            &self.arrange_locked,
            &self.transport_feedback,
        );
        if cleared {
            self.status.set("AUTOMATION LANE CLEARED".to_owned());
            true
        } else {
            false
        }
    }

    /// E in ARRANGE automation mode / Arrange menu: cycles the curve
    /// shape of every selected automation point on the active lane
    /// (Shortcut -> Linear -> Step -> Bezier -> Shortcut) inside one
    /// undo transaction.
    fn cycle_selected_auto_curve_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = effective_auto_points(self.auto_point.get(), &self.auto_points.get());
        if effective.is_empty() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        use hirari_core_bridge::project_contracts::Curve;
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
        let mut next_curve = None;
        for index in &effective {
            if let Some(point) = points.get_mut(*index) {
                let cycled = match point.curve {
                    Curve::Shortcut(weight) => {
                        let next = if weight <= -0.25 {
                            0.0
                        } else if weight < 0.25 {
                            0.5
                        } else {
                            -0.5
                        };
                        Curve::Shortcut(next)
                    }
                    Curve::Shaped(_) => Curve::Shortcut(0.0),
                };
                point.curve = cycled;
                next_curve = Some(cycled);
            }
        }
        let Some(next_curve) = next_curve else {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        };
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Cycle Automation Curve");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Automation curve", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            if ended {
                let name = crate::ui_shared::arrange_model::curve_shape_name(next_curve);
                self.status.set(if effective.len() == 1 {
                    format!("AUTOMATION CURVE {name}")
                } else {
                    format!("{} POINTS CURVE {name}", effective.len())
                });
            }
            true
        } else {
            abort_undo_checked(core, "Automation curve", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            false
        }
    }

    fn set_cycle_from_selection_action(&self) -> bool {
        let (start, end) = match self.selection_bounds_for_range() {
            Ok(bounds) => bounds,
            Err(message) => {
                self.set_transport_feedback(message.to_owned());
                return false;
            }
        };
        if !(start.is_finite() && end.is_finite()) || end <= start {
            self.set_transport_feedback("Set loop range FAILED".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Set loop range FAILED".to_owned());
            return false;
        };
        if !core.set_cycle_range(
            core.beats_to_samples(f64::from(start)),
            core.beats_to_samples(f64::from(end)),
            true,
        ) {
            self.set_transport_feedback("Set loop range FAILED".to_owned());
            return false;
        }
        self.loop_enabled.set(true);
        self.cycle_start_beats.set(start);
        self.cycle_end_beats.set(end);
        self.status.set(format!("CYCLE RANGE {start:.2}–{end:.2}"));
        true
    }

    /// Q in the MIDI editor: quantize the current track at the cycled
    /// strength with the same Core call and engine republish as the Q
    /// toolbar button, then bump the piano dirty/revision pair so the
    /// roll repaints.
    fn quantize_piano_track_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let track = self.piano_track.get();
        if track == 0 {
            self.status.set("No track selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        const QUANTIZE_STRENGTHS: [f32; 4] = [1.0, 0.75, 0.5, 0.25];
        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
        let strength = QUANTIZE_STRENGTHS[(self.quantize_strength.get() as usize).min(3)];
        if core.quantize_track_midi(track, step, strength) {
            republish_notes_from_engine(core, &self.piano_notes);
            self.dirty_piano
                .set((track, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
            self.status
                .set(format!("QUANTIZED · {}%", (strength * 100.0) as u32));
            true
        } else {
            self.set_transport_feedback("Quantize FAILED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+H in the MIDI editor: deterministic seeded
    /// timing/velocity humanize on the current track through the same
    /// Core call as the HUMANIZE button, then republish the roll.
    fn humanize_piano_track_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let track = self.piano_track.get();
        if track == 0 {
            self.status.set("No track selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        if core.humanize_track_midi(track, 0.05, 20, 0x9E3779B97F4A7C15) {
            republish_notes_from_engine(core, &self.piano_notes);
            self.dirty_piano
                .set((track, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
            self.status.set("HUMANIZED · 5% / 20 VEL".to_owned());
            true
        } else {
            self.set_transport_feedback("Humanize FAILED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+W in the MIDI editor: 50% swing on the current
    /// track at the current snap subdivision, same Core call as the
    /// SWING button, then republish the roll.
    fn swing_piano_track_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let track = self.piano_track.get();
        if track == 0 {
            self.status.set("No track selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        let division = self.arrange_snap_division.get().max(1.0);
        let step = 4.0 / division;
        if core.swing_track_midi(track, step, 0.5) {
            republish_notes_from_engine(core, &self.piano_notes);
            self.dirty_piano
                .set((track, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
            self.status
                .set(format!("SWUNG · 50% @ 1/{}", division as u32));
            true
        } else {
            self.set_transport_feedback("Swing FAILED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+G in the MIDI editor: applies the selected
    /// groove template to the effective selected notes range (or the
    /// whole track when nothing is selected) at the cycled quantize
    /// strength, mirroring the piano toolbar APPLY button.
    fn apply_groove_piano_track_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Apply groove FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No track selected".to_owned());
            return false;
        }
        let groove_id = self.groove_selected.get();
        if groove_id == 0 {
            self.set_transport_feedback("No groove selected".to_owned());
            return false;
        }
        const STRENGTHS: [f32; 4] = [1.0, 0.75, 0.5, 0.25];
        let strength = STRENGTHS[(self.quantize_strength.get() as usize).min(3)];
        let notes = self.piano_notes.get();
        let mut range: Option<(f32, f32)> = None;
        for index in self.keyboard_effective_selected_notes() {
            if let Some(note) = notes.get(index).filter(|note| note.track_id == track_id) {
                let start = note.start_beat;
                let end = note.start_beat + note.length_beats.max(0.0);
                range = Some(match range {
                    Some((lo, hi)) => (lo.min(start), hi.max(end)),
                    None => (start, end),
                });
            }
        }
        let applied = match range {
            Some((start, end)) if end > start => core.apply_groove_to_midi_range(
                track_id,
                core.beats_to_samples(f64::from(start.max(0.0))),
                core.beats_to_samples(f64::from(end.max(0.0))),
                groove_id,
                strength,
            ),
            _ => core.apply_groove_to_track_midi(track_id, groove_id, strength),
        };
        if engine_checked(applied, "Apply groove", |msg| {
            self.set_transport_feedback(msg)
        }) {
            republish_notes_from_engine(core, &self.piano_notes);
            self.dirty_piano
                .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
            let name = self
                .groove_templates
                .get()
                .iter()
                .find(|groove| groove.id == groove_id)
                .map(|groove| groove.name.clone())
                .unwrap_or_else(|| groove_id.to_string());
            self.status.set(format!("GROOVE APPLIED: {name}"));
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+T in the MIDI editor: extracts a groove template
    /// from the effective selected notes range (or the whole track) at
    /// the current snap grid, selects the new template and refreshes the
    /// groove mirror, mirroring the piano toolbar EXTRACT button.
    fn extract_groove_piano_track_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Extract groove FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No track selected".to_owned());
            return false;
        }
        let notes = self.piano_notes.get();
        let mut range: Option<(f32, f32)> = None;
        for index in self.keyboard_effective_selected_notes() {
            if let Some(note) = notes.get(index).filter(|note| note.track_id == track_id) {
                let start = note.start_beat;
                let end = note.start_beat + note.length_beats.max(0.0);
                range = Some(match range {
                    Some((lo, hi)) => (lo.min(start), hi.max(end)),
                    None => (start, end),
                });
            }
        }
        let (start_sample, end_sample) = match range {
            Some((start, end)) if end > start => (
                core.beats_to_samples(f64::from(start.max(0.0))),
                core.beats_to_samples(f64::from(end.max(0.0))),
            ),
            _ => (0, u64::MAX / 4),
        };
        let grid = 4.0 / self.arrange_snap_division.get().max(1.0);
        match core.extract_groove_from_midi(track_id, grid, start_sample, end_sample) {
            Some(id) => {
                self.groove_selected.set(id);
                let parsed =
                    crate::ui_shared::arrange_model::try_parse_grooves(&core.grooves_json());
                let name = parsed
                    .as_ref()
                    .and_then(|templates| {
                        templates
                            .iter()
                            .find(|groove| groove.id == id)
                            .map(|groove| groove.name.clone())
                    })
                    .unwrap_or_else(|| id.to_string());
                if let Some(templates) = parsed {
                    self.groove_templates.set(templates);
                }
                self.status.set(format!("GROOVE EXTRACTED: {name}"));
                true
            }
            None => {
                engine_checked(false, "Extract groove", |msg| {
                    self.set_transport_feedback(msg)
                });
                false
            }
        }
    }

    /// Ctrl/Cmd+Alt+Shift+K in the MIDI editor: converts the current
    /// track clip controller lanes (pitch bend and enabled CC lanes) into
    /// per-note expression curves through the Core Cubase-default setup,
    /// then republishes the roll and reports the converted summary.
    fn convert_controllers_to_note_expression_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("NOTE EXPRESSION CONVERT FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No track selected".to_owned());
            return false;
        }
        let summary: Option<serde_json::Value> = serde_json::from_str(
            &core.convert_midi_controllers_to_note_expression_json(track_id, ""),
        )
        .ok();
        let Some(summary) = summary.filter(|summary| summary["ok"] == serde_json::json!(true))
        else {
            self.set_transport_feedback("NOTE EXPRESSION CONVERT FAILED".to_owned());
            return false;
        };
        let converted = summary["converted_points"].as_u64().unwrap_or(0);
        let remaining = summary["remaining_events"].as_u64().unwrap_or(0);
        let updated = summary["updated_notes"].as_u64().unwrap_or(0);
        republish_notes_from_engine(core, &self.piano_notes);
        self.dirty_piano
            .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        self.status.set(format!(
            "NOTE EXPRESSION: {converted} POINTS ON {updated} NOTES ({remaining} LEFT)"
        ));
        true
    }
}
