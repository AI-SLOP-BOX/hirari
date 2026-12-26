

impl HirariAmeApp {


    /// Ctrl/Cmd+Alt+N in ARRANGE automation mode / Arrange menu:
    /// inserts a point at the playhead with the lane interpolated value,
    /// selects it, and commits one undo entry.
    /// Ctrl/Cmd+Alt+Shift+Backspace in ARRANGE automation mode and Arrange
    /// menu: removes the active-lane automation point sitting exactly on
    /// the playhead (one undo step).
    fn delete_automation_point_at_playhead_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Automation edit FAILED".to_owned());
            return false;
        };
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        if track_id == 0 {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return false;
        }
        let beat = f64::from(self.playhead_beats.get().max(0.0));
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
        let Some(index) = points
            .iter()
            .position(|point| (f64::from(point.beat) - beat).abs() < 1.0e-3)
        else {
            self.status
                .set("NO AUTOMATION POINT AT PLAYHEAD".to_owned());
            return true;
        };
        let removed_beat = points[index].beat;
        points.remove(index);
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Delete Automation Point");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Delete automation point", |msg| {
                self.set_transport_feedback(msg)
            });
            self.tracks.set(HirariAmeApp::read_arrange_tracks(core));
            self.auto_point.set(None);
            self.auto_points.set(Vec::new());
            if ended {
                self.status
                    .set(format!("AUTOMATION POINT DELETED @ {removed_beat:.2}"));
            }
            ended
        } else {
            abort_undo_checked(core, "Automation edit", |msg| {
                let current = self.transport_feedback.get();
                self.transport_feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
            false
        }
    }

    fn add_automation_point_at_playhead_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else { return false };
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        if track_id == 0 {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return false;
        }
        let beat = f64::from(self.playhead_beats.get().max(0.0));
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
        if let Some(existing) = points
            .iter()
            .position(|point| (f64::from(point.beat) - beat).abs() < 1.0e-3)
        {
            self.auto_point.set(Some(existing));
            self.auto_points.set(Vec::new());
            self.status.set("AUTOMATION POINT ALREADY HERE".to_owned());
            return true;
        }
        let (lower, upper) = match lane {
            0 => (0.0_f32, 2.0_f32),
            1 => (-1.0_f32, 1.0_f32),
            _ => (0.0_f32, 1.0_f32),
        };
        let value = if points.is_empty() {
            match lane {
                0 => 1.0,
                1 => 0.0,
                _ => 0.0,
            }
        } else {
            points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            let beat_f = beat as f32;
            if let Some(left) = points.iter().rev().find(|point| point.beat <= beat_f) {
                match points
                    .iter()
                    .find(|point| point.beat > left.beat)
                    .filter(|right| right.beat >= beat_f)
                {
                    Some(right) => {
                        let span = right.beat - left.beat;
                        let amount = if span > 1.0e-6 {
                            ((beat_f - left.beat) / span).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        crate::ui_shared::arrange_model::automation_segment_value(
                            left.value,
                            right.value,
                            amount,
                            left.curve,
                        )
                    }
                    None => left.value,
                }
            } else {
                points[0].value
            }
        }
        .clamp(lower, upper);
        let insert_index = points
            .iter()
            .position(|point| f64::from(point.beat) > beat)
            .unwrap_or(points.len());
        points.insert(
            insert_index,
            crate::ui_shared::arrange_model::AutomationPoint {
                beat: beat as f32,
                value,
                curve: hirari_core_bridge::project_contracts::Curve::default(),
            },
        );
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Add Automation Point");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Add automation point", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            if ended {
                self.auto_point.set(Some(insert_index));
                self.auto_points.set(Vec::new());
                self.status
                    .set(format!("AUTOMATION POINT {value:.2} @ {beat:.2} BEATS"));
            }
            true
        } else {
            abort_undo_checked(core, "Add automation point", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            false
        }
    }

    /// Alt+Left/Right in ARRANGE automation mode with selected points:
    /// shifts every selected point beat by one snap step (clamped at 0),
    /// refusing when the target beat collides with an unselected point,
    /// inside one undo transaction.
    fn nudge_selected_auto_beats_keyboard(&self, direction: f32) -> bool {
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
        let step = f32::from(self.clipboard_snap_step()) * direction;
        let mut targets: Vec<(usize, f32)> = Vec::new();
        for index in &effective {
            let target = (points[*index].beat + step).max(0.0);
            if (target - points[*index].beat).abs() < 1.0e-5 {
                continue;
            }
            let collision = points.iter().enumerate().any(|(other_index, other)| {
                !effective.contains(&other_index) && (other.beat - target).abs() < 0.01
            });
            if collision {
                self.status.set("AUTOMATION BEAT OCCUPIED".to_owned());
                return true;
            }
            targets.push((*index, target));
        }
        if targets.is_empty() {
            self.status.set(
                if direction < 0.0 {
                    "AUTOMATION AT START"
                } else {
                    "AUTOMATION NUDGE"
                }
                .to_owned(),
            );
            return true;
        }
        let expected: Vec<(f32, f32)> = targets
            .iter()
            .map(|(index, target)| (*target, points[*index].value))
            .collect();
        for (index, target) in &targets {
            points[*index].beat = *target;
        }
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Nudge Automation Points");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Automation nudge", |msg| {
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
                let moved = targets.len();
                self.status.set(if moved == 1 {
                    format!("AUTOMATION BEAT {:.2}", targets[0].1)
                } else {
                    format!("{moved} POINTS MOVED {step:+.2} BEATS")
                });
            }
            true
        } else {
            abort_undo_checked(core, "Automation nudge", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            false
        }
    }

    /// Alt+Up/Down in ARRANGE automation mode with selected points:
    /// trims every selected point value by delta inside the active
    /// lane clamp, in one undo transaction.
    fn adjust_selected_auto_values_keyboard(&self, delta: f32) -> bool {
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
        let (lower, upper) = match lane {
            0 => (0.0_f32, 2.0_f32),
            1 => (-1.0_f32, 1.0_f32),
            _ => (0.0_f32, 1.0_f32),
        };
        let mut last_value = 0.0_f32;
        let mut changed = 0usize;
        for index in &effective {
            if let Some(point) = points.get_mut(*index) {
                let next = (point.value + delta).clamp(lower, upper);
                if (next - point.value).abs() > 1.0e-5 {
                    point.value = next;
                    changed += 1;
                }
                last_value = next;
            }
        }
        if changed == 0 {
            self.status.set(
                if delta > 0.0 {
                    "AUTOMATION VALUE AT MAXIMUM"
                } else {
                    "AUTOMATION VALUE AT MINIMUM"
                }
                .to_owned(),
            );
            return true;
        }
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Adjust Automation Values");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Automation value", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            if ended {
                self.status.set(if changed == 1 {
                    format!("AUTOMATION VALUE {last_value:.2}")
                } else {
                    format!("{changed} POINTS VALUE ADJUSTED")
                });
            }
            true
        } else {
            abort_undo_checked(core, "Automation value", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+0 in ARRANGE automation mode: resets every
    /// selected point to its lane default (volume 1.0, pan 0.0,
    /// plug-in 0.0) inside the lane clamp, in one undo transaction.
    fn reset_selected_auto_values_keyboard(&self) -> bool {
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
        let default_value = if lane == 0 { 1.0_f32 } else { 0.0_f32 };
        let mut changed = 0usize;
        for index in &effective {
            if let Some(point) = points.get_mut(*index) {
                if (point.value - default_value).abs() > 1.0e-5 {
                    point.value = default_value;
                    changed += 1;
                }
            }
        }
        if changed == 0 {
            self.status
                .set("AUTOMATION VALUES ALREADY DEFAULT".to_owned());
            return true;
        }
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Reset Automation Values");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let ended = end_undo_checked(core, "Automation reset", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            if ended {
                self.status.set(if changed == 1 {
                    "AUTOMATION VALUE RESET TO DEFAULT".to_owned()
                } else {
                    format!("{changed} POINTS RESET TO DEFAULT")
                });
            }
            true
        } else {
            abort_undo_checked(core, "Automation reset", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(core);
            false
        }
    }

    /// Alt+Shift+Up/Down in ARRANGE automation mode: scales the effective
    /// selected automation values by 1.10 or 0.90 through the shared
    /// transform helper (one undo transaction, lane-clamped) and mirrors
    /// the result message on the status line.
    fn scale_selected_auto_values_keyboard(&self, scale: f32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        if effective_auto_points(self.auto_point.get(), &self.auto_points.get()).is_empty() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Automation edit FAILED".to_owned());
            return false;
        };
        let committed = HirariAmeApp::transform_selected_auto_points(
            core,
            &self.tracks,
            &self.auto_point,
            &self.auto_points,
            &self.auto_track,
            &self.auto_lane,
            &self.arrange_locked,
            &self.transport_feedback,
            scale,
            0.0,
        );
        if committed {
            if let Some(message) = self.transport_feedback.get() {
                self.status.set(message);
            }
            true
        } else {
            false
        }
    }

    /// Copies the effective automation point selection from the active
    /// lane onto the internal automation clipboard, preserving relative
    /// beats, values and curve shapes. Returns false when nothing is
    /// selected.
    fn copy_selected_auto_points_keyboard(&self) -> bool {
        let effective = effective_auto_points(self.auto_point.get(), &self.auto_points.get());
        if effective.is_empty() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return false;
        };
        let points: &[crate::ui_shared::arrange_model::AutomationPoint] = match lane {
            0 => &track.volume_automation,
            1 => &track.pan_automation,
            lane_index => {
                let Some(lane_data) = track.plugin_automation.get((lane_index - 2) as usize) else {
                    self.set_transport_feedback("No automation lane selected".to_owned());
                    return false;
                };
                &lane_data.points
            }
        };
        if effective.iter().any(|index| *index >= points.len()) {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let mut selected: Vec<_> = effective
            .iter()
            .filter_map(|index| points.get(*index))
            .collect();
        selected.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        let base_beat = selected.first().map_or(0.0, |point| point.beat);
        let clipboard: Vec<AutoClipboardPoint> = selected
            .iter()
            .take(512)
            .map(|point| AutoClipboardPoint {
                offset_beats: (point.beat - base_beat).max(0.0),
                value: point.value,
                curve: point.curve,
            })
            .collect();
        let count = clipboard.len();
        self.auto_clipboard.set(clipboard);
        self.auto_clipboard_origin.set(base_beat);
        self.status.set(format!("{count} AUTOMATION POINTS COPIED"));
        true
    }

    /// Pastes the automation clipboard at the playhead on the active
    /// lane inside one undo transaction, clamping values to the lane
    /// range and merging points that land on an existing beat.
    fn paste_auto_points_keyboard(&self) -> bool {
        let clipboard = self.auto_clipboard.get();
        if clipboard.is_empty() {
            self.set_transport_feedback("No automation points copied".to_owned());
            return false;
        }
        let base = f64::from(self.playhead_beats.get().max(0.0));
        let count = self.insert_auto_points_at_base_keyboard(base, &clipboard);
        if count > 0 {
            self.status
                .set(format!("{count} AUTOMATION POINTS PASTED @ {base:.2}"));
            true
        } else {
            false
        }
    }

    /// Ctrl+Shift+V in automation mode / Edit menu: pastes the copied
    /// automation points back at the earliest copied beat, selecting
    /// the pasted points inside one undo transaction.
    fn paste_auto_points_at_original_keyboard(&self) -> bool {
        let clipboard = self.auto_clipboard.get();
        if clipboard.is_empty() {
            self.set_transport_feedback("No automation points copied".to_owned());
            return false;
        }
        let base = f64::from(self.auto_clipboard_origin.get().max(0.0));
        let count = self.insert_auto_points_at_base_keyboard(base, &clipboard);
        if count > 0 {
            self.status.set(format!(
                "{count} AUTOMATION POINTS PASTED AT ORIGINAL POSITION"
            ));
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+N in ARRANGE automation mode: duplicates the
    /// selected automation points at the snapped playhead preserving
    /// their relative beats, selects the new points and reports the count.
    fn duplicate_selected_auto_points_to_playhead_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let effective = effective_auto_points(self.auto_point.get(), &self.auto_points.get());
        if effective.is_empty() {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let track_id = self.auto_track.get();
        let lane = self.auto_lane.get();
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            self.set_transport_feedback("No automation lane selected".to_owned());
            return false;
        };
        let points: &[crate::ui_shared::arrange_model::AutomationPoint] = match lane {
            0 => &track.volume_automation,
            1 => &track.pan_automation,
            lane_index => {
                let Some(lane_data) = track.plugin_automation.get((lane_index - 2) as usize) else {
                    self.set_transport_feedback("No automation lane selected".to_owned());
                    return false;
                };
                &lane_data.points
            }
        };
        if effective.iter().any(|index| *index >= points.len()) {
            self.set_transport_feedback("No automation point selected".to_owned());
            return false;
        }
        let mut selected: Vec<_> = effective
            .iter()
            .filter_map(|index| points.get(*index))
            .collect();
        selected.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        let base_beat = selected.first().map_or(0.0, |point| point.beat);
        let entries: Vec<AutoClipboardPoint> = selected
            .iter()
            .take(512)
            .map(|point| AutoClipboardPoint {
                offset_beats: (point.beat - base_beat).max(0.0),
                value: point.value,
                curve: point.curve,
            })
            .collect();
        let base = self.clipboard_snapped_playhead();
        let count = self.insert_auto_points_at_base_keyboard(base, &entries);
        if count > 0 {
            self.status
                .set(format!("{count} AUTOMATION POINTS DUPLICATED TO PLAYHEAD"));
            true
        } else {
            false
        }
    }
}
