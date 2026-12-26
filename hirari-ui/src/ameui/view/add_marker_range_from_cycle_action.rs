

impl HirariAmeApp {


    /// Ctrl/Cmd+Alt+Shift+R / Arrange menu: creates a ranged marker over
    /// the current cycle range (start..end) with the next free id, using
    /// the Core ranged-marker setter and republishing the marker mirror.
    fn add_marker_range_from_cycle_action(&self) -> bool {
        let start = f64::from(self.cycle_start_beats.get());
        let end = f64::from(self.cycle_end_beats.get());
        if !(start.is_finite() && end.is_finite()) || end <= start + 1.0e-4 {
            self.set_transport_feedback("Set a cycle range first".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Add marker range FAILED".to_owned());
            return false;
        };
        let next_id = self
            .markers
            .get()
            .iter()
            .map(|marker| marker.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let name = format!("Marker {next_id}");
        if core.upsert_marker_with_end_beat(next_id, &name, start, "#646496", Some(end)) {
            self.markers.set(parse_markers(&core.markers_json()));
            self.status
                .set(format!("MARKER RANGE ADDED · {name} @ {start:.2}–{end:.2}"));
            true
        } else {
            self.set_transport_feedback("Add marker range FAILED".to_owned());
            false
        }
    }

    /// Arrange menu: creates a ranged marker spanning the current keyboard
    /// selection (clips, MIDI notes or automation points).
    fn add_marker_range_from_selection_action(&self) -> bool {
        let (start, end) = match self.selection_bounds_for_range() {
            Ok(bounds) => bounds,
            Err(message) => {
                self.set_transport_feedback(message.to_owned());
                return false;
            }
        };
        let start = f64::from(start);
        let end = f64::from(end);
        if !(start.is_finite() && end.is_finite()) || end <= start + 1.0e-4 {
            self.set_transport_feedback("No selection range".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Add marker range FAILED".to_owned());
            return false;
        };
        let next_id = self
            .markers
            .get()
            .iter()
            .map(|marker| marker.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let name = format!("Marker {next_id}");
        if core.upsert_marker_with_end_beat(next_id, &name, start, "#646496", Some(end)) {
            self.markers.set(parse_markers(&core.markers_json()));
            self.status
                .set(format!("MARKER RANGE ADDED · {name} @ {start:.2}–{end:.2}"));
            true
        } else {
            self.set_transport_feedback("Add marker range FAILED".to_owned());
            false
        }
    }

    /// Arrange menu: copies the cycle range onto the independent punch
    /// locators in samples, keeping the current punch on/off state. A
    /// missing/empty cycle reports Set a cycle range first.
    fn set_punch_from_cycle_action(&self) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("Set punch range FAILED".to_owned());
            return false;
        };
        let start = core.cycle_start_sample();
        let end = core.cycle_end_sample();
        if end <= start {
            self.set_transport_feedback("Set a cycle range first".to_owned());
            return false;
        }
        if core.set_punch_points(Some(start), Some(end), core.is_punch_enabled()) {
            self.set_transport_feedback(format!("Punch in {start} · out {end}"));
            true
        } else {
            self.set_transport_feedback("Set punch range FAILED".to_owned());
            false
        }
    }

    /// Arrange menu: sets the punch locators to the bounds of the
    /// current keyboard selection (selected clips, MIDI notes or
    /// automation points), keeping the punch on/off state.
    fn set_punch_from_selection_action(&self) -> bool {
        let (start, end) = match self.selection_bounds_for_range() {
            Ok(bounds) => bounds,
            Err(message) => {
                self.set_transport_feedback(message.to_owned());
                return false;
            }
        };
        if !(start.is_finite() && end.is_finite()) || end <= start + 1.0e-4 {
            self.set_transport_feedback("No selection range".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Set punch range FAILED".to_owned());
            return false;
        };
        let start_sample = core.beats_to_samples(f64::from(start.max(0.0)));
        let end_sample = core.beats_to_samples(f64::from(end.max(0.0)));
        if end_sample <= start_sample {
            self.set_transport_feedback("No selection range".to_owned());
            return false;
        }
        if core.set_punch_points(
            Some(start_sample),
            Some(end_sample),
            core.is_punch_enabled(),
        ) {
            self.set_transport_feedback(format!("Punch in {start_sample} · out {end_sample}"));
            true
        } else {
            self.set_transport_feedback("Set punch range FAILED".to_owned());
            false
        }
    }

    /// Arrange menu: engages the transport cycle over the independent
    /// punch locators (enabling the loop and refreshing the local brace
    /// mirror), mirroring the cycle-to-punch direction.
    fn set_cycle_from_punch_action(&self) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("Set loop range FAILED".to_owned());
            return false;
        };
        let (Some(start), Some(end)) = (core.punch_start_sample(), core.punch_end_sample()) else {
            self.set_transport_feedback("Set punch in and out first".to_owned());
            return false;
        };
        if end <= start {
            self.set_transport_feedback("Set punch in and out first".to_owned());
            return false;
        }
        if !core.set_cycle_range(start, end, true) {
            self.set_transport_feedback("Set loop range FAILED".to_owned());
            return false;
        }
        let start_beat = core.samples_to_beats(start);
        let end_beat = core.samples_to_beats(end);
        self.loop_enabled.set(true);
        self.cycle_start_beats.set(start_beat as f32);
        self.cycle_end_beats.set(end_beat as f32);
        self.status
            .set(format!("CYCLE RANGE {start_beat:.2}–{end_beat:.2}"));
        true
    }

    /// Ctrl/Cmd+Alt+Shift+O / Arrange menu: cycles the automation record
    /// mode through READ / WRITE / TOUCH / LATCH / AUTO-PUNCH through
    /// Core, reporting the accepted mode or AUTO MODE REJECTED.
    fn cycle_auto_record_mode_keyboard(&self) -> bool {
        const AUTO_MODES: [&str; 5] = ["READ", "WRITE", "TOUCH", "LATCH", "AUTO-PUNCH"];
        let next = (self.auto_record_mode.get() + 1) % 5;
        let Some(core) = &self.core else {
            self.status.set("AUTO MODE REJECTED".to_owned());
            return false;
        };
        if core.set_automation_record_mode(next) {
            self.auto_record_mode.set(next);
            self.status
                .set(format!("AUTO {}", AUTO_MODES[next as usize]));
            true
        } else {
            self.status.set("AUTO MODE REJECTED".to_owned());
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+M / Arrange menu: engages the transport cycle
    /// over the ranged marker sitting at the playhead (within 0.05 beat),
    /// refreshing the local cycle mirror so the brace follows the marker.
    fn set_cycle_from_marker_at_playhead_action(&self) -> bool {
        let playhead = f64::from(self.playhead_beats.get());
        let target = self.markers.get().into_iter().min_by(|a, b| {
            (f64::from(a.beat) - playhead)
                .abs()
                .partial_cmp(&(f64::from(b.beat) - playhead).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let Some(marker) = target else {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return false;
        };
        if (marker.beat - playhead).abs() > 0.05 {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Set cycle FAILED".to_owned());
            return false;
        };
        let Some(end_beat) = marker.end_beat else {
            // A point marker arms the section up to the next marker,
            // matching a click on the marker chip in the ruler.
            let next = self
                .markers
                .get()
                .into_iter()
                .filter(|other| other.beat > marker.beat + 1.0e-3)
                .min_by(|a, b| a.beat.total_cmp(&b.beat));
            let Some(next) = next else {
                self.set_transport_feedback("Marker has no range".to_owned());
                return false;
            };
            let start_sample = core.beats_to_samples(marker.beat);
            let end_sample = core.beats_to_samples(next.beat);
            if end_sample <= start_sample || !core.set_cycle_range(start_sample, end_sample, true) {
                self.set_transport_feedback("Set cycle FAILED".to_owned());
                return false;
            }
            self.cycle_start_beats.set(marker.beat as f32);
            self.cycle_end_beats.set(next.beat as f32);
            self.loop_enabled.set(true);
            self.status
                .set(format!("CYCLE FROM MARKER · {}", marker.label.trim()));
            return true;
        };
        if !core.set_cycle_from_marker(marker.id) {
            self.set_transport_feedback("Set cycle FAILED".to_owned());
            return false;
        }
        self.cycle_start_beats.set(marker.beat as f32);
        self.cycle_end_beats.set(end_beat as f32);
        self.loop_enabled.set(true);
        self.status
            .set(format!("CYCLE FROM MARKER · {}", marker.label.trim()));
        true
    }

    /// Deletes the marker sitting at the playhead (within 0.05 beat),
    /// refreshing the marker mirror and reporting the removed label.
    fn delete_marker_at_playhead_action(&self) -> bool {
        let playhead = f64::from(self.playhead_beats.get());
        let target = self.markers.get().into_iter().min_by(|a, b| {
            (f64::from(a.beat) - playhead)
                .abs()
                .partial_cmp(&(f64::from(b.beat) - playhead).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let Some(marker) = target else {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return false;
        };
        if (f64::from(marker.beat) - playhead).abs() > 0.05 {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Delete marker FAILED".to_owned());
            return false;
        };
        if !core.delete_marker(marker.id) {
            self.set_transport_feedback("Delete marker FAILED".to_owned());
            return false;
        }
        self.markers.set(parse_markers(&core.markers_json()));
        self.status
            .set(format!("MARKER DELETED · {}", marker.label.trim()));
        true
    }

    /// Ctrl/Cmd+Alt+Shift+, / . in ARRANGE and Arrange > Markers: nudges
    /// the marker sitting at the playhead by one snap step (preserving a
    /// ranged marker's span) and moves the playhead with it as one
    /// marker-history entry.
    fn nudge_marker_at_playhead_keyboard(&self, direction: f32) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let playhead = f64::from(self.playhead_beats.get());
        let target = self.markers.get().into_iter().min_by(|a, b| {
            (a.beat - playhead)
                .abs()
                .partial_cmp(&(b.beat - playhead).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let Some(marker) = target else {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return false;
        };
        if (marker.beat - playhead).abs() > 0.05 {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return false;
        }
        let step = f64::from(self.clipboard_snap_step()) * f64::from(direction);
        let new_beat = marker.beat + step;
        if new_beat < -1.0e-4 {
            self.status.set("MARKER AT START".to_owned());
            return true;
        }
        let new_beat = new_beat.max(0.0);
        let new_end = marker.end_beat.map(|end| end + (new_beat - marker.beat));
        let Some(core) = &self.core else {
            self.set_transport_feedback("Move marker FAILED".to_owned());
            return false;
        };
        if !core.move_marker(marker.id, new_beat, new_end) {
            self.set_transport_feedback("MOVE MARKER REJECTED".to_owned());
            return false;
        }
        core.set_playhead(core.beats_to_samples(new_beat));
        self.playhead_beats.set(new_beat);
        self.markers.set(parse_markers(&core.markers_json()));
        self.status.set(match new_end {
            Some(end) => format!("MARKER {} {:.2}..{:.2}", marker.label, new_beat, end),
            None => format!("MARKER {} @ {:.2}", marker.label, new_beat),
        });
        true
    }

    /// Arrange > Markers: trims the ranged marker spanning the playhead
    /// so its range start lands on the playhead beat, keeping the end
    /// fixed (one undo step).
    fn set_marker_range_start_at_playhead_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let playhead = f64::from(self.playhead_beats.get());
        let target = self
            .markers
            .get()
            .into_iter()
            .filter(|marker| {
                marker
                    .end_beat
                    .is_some_and(|end| marker.beat < playhead - 1.0e-3 && playhead < end - 1.0e-3)
            })
            .min_by(|a, b| a.beat.total_cmp(&b.beat));
        let Some(marker) = target else {
            self.set_transport_feedback("No ranged marker spans the playhead".to_owned());
            return false;
        };
        let Some(end_beat) = marker.end_beat else {
            return false;
        };
        let Some(core) = &self.core else {
            self.set_transport_feedback("Set marker range FAILED".to_owned());
            return false;
        };
        if !core.move_marker(marker.id, playhead, Some(end_beat)) {
            self.set_transport_feedback("SET MARKER RANGE REJECTED".to_owned());
            return false;
        }
        self.markers.set(parse_markers(&core.markers_json()));
        self.status.set(format!(
            "MARKER {} {:.2}..{:.2}",
            marker.label, playhead, end_beat
        ));
        true
    }

    /// Arrange > Markers: trims the ranged marker spanning the playhead
    /// so its range end lands on the playhead beat (one undo step).
    fn set_marker_range_end_at_playhead_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let playhead = f64::from(self.playhead_beats.get());
        let target = self
            .markers
            .get()
            .into_iter()
            .filter(|marker| {
                marker
                    .end_beat
                    .is_some_and(|end| marker.beat < playhead - 1.0e-3 && playhead < end - 1.0e-3)
            })
            .min_by(|a, b| a.beat.total_cmp(&b.beat));
        let Some(marker) = target else {
            self.set_transport_feedback("No ranged marker spans the playhead".to_owned());
            return false;
        };
        let Some(core) = &self.core else {
            self.set_transport_feedback("Set marker range FAILED".to_owned());
            return false;
        };
        if !core.set_marker_range(marker.id, Some(playhead)) {
            self.set_transport_feedback("SET MARKER RANGE REJECTED".to_owned());
            return false;
        }
        self.markers.set(parse_markers(&core.markers_json()));
        self.status.set(format!(
            "MARKER {} {:.2}..{:.2}",
            marker.label, marker.beat, playhead
        ));
        true
    }

    /// Arrange > Markers: turns the ranged marker sitting at the
    /// playhead into a point marker (one undo step).
    fn clear_marker_range_at_playhead_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let playhead = f64::from(self.playhead_beats.get());
        let target = self
            .markers
            .get()
            .into_iter()
            .filter(|marker| marker.end_beat.is_some())
            .min_by(|a, b| {
                (a.beat - playhead)
                    .abs()
                    .partial_cmp(&(b.beat - playhead).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        let Some(marker) = target else {
            self.set_transport_feedback("No ranged marker at playhead".to_owned());
            return false;
        };
        if (marker.beat - playhead).abs() > 0.05 {
            self.set_transport_feedback("No ranged marker at playhead".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Clear marker range FAILED".to_owned());
            return false;
        };
        if !core.set_marker_range(marker.id, None) {
            self.set_transport_feedback("CLEAR MARKER RANGE REJECTED".to_owned());
            return false;
        }
        self.markers.set(parse_markers(&core.markers_json()));
        self.status
            .set(format!("MARKER RANGE CLEARED · {}", marker.label));
        true
    }

    /// Alt+Shift+K in ARRANGE/MIDI and Arrange > Markers: cycles the
    /// color of the marker sitting at the playhead through the marker
    /// palette, preserving its label, beat and range (one undo step).
    fn cycle_marker_color_at_playhead_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let playhead = f64::from(self.playhead_beats.get());
        let target = self.markers.get().into_iter().min_by(|a, b| {
            (a.beat - playhead)
                .abs()
                .partial_cmp(&(b.beat - playhead).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let Some(marker) = target else {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return false;
        };
        if (marker.beat - playhead).abs() > 0.05 {
            self.set_transport_feedback("No marker at playhead".to_owned());
            return false;
        }
        crate::ameui::cards::markers_card::cycle_marker_color_for_id(
            &self.core,
            &self.markers,
            &self.status,
            &self.transport_feedback,
            false,
            marker.id,
        )
    }

    /// Arrange > Markers: splits the ranged marker spanning the playhead
    /// into two adjacent ranges at the playhead as one undo step.
    fn split_marker_range_at_playhead_action(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let playhead = f64::from(self.playhead_beats.get());
        let target = self
            .markers
            .get()
            .into_iter()
            .filter(|marker| {
                marker
                    .end_beat
                    .is_some_and(|end| marker.beat < playhead - 1.0e-3 && playhead < end - 1.0e-3)
            })
            .min_by(|a, b| a.beat.total_cmp(&b.beat));
        let Some(marker) = target else {
            self.set_transport_feedback("No ranged marker spans the playhead".to_owned());
            return false;
        };
        let Some(core) = &self.core else {
            self.set_transport_feedback("Split marker range FAILED".to_owned());
            return false;
        };
        let Some(new_id) = core.split_marker_range(marker.id, playhead) else {
            self.set_transport_feedback("SPLIT MARKER RANGE REJECTED".to_owned());
            return false;
        };
        self.markers.set(parse_markers(&core.markers_json()));
        self.status.set(format!(
            "MARKER RANGE SPLIT · {} @ {:.2} · NEW MARKER {}",
            marker.label, playhead, new_id
        ));
        true
    }

    /// Arrange > Markers: removes every marker as one marker-history
    /// entry (one undo restores the whole table).
    fn clear_all_markers_keyboard(&self) -> bool {
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("Clear markers FAILED".to_owned());
            return false;
        };
        if self.markers.get().is_empty() {
            self.status.set("NO MARKERS TO CLEAR".to_owned());
            return true;
        }
        let removed = core.clear_markers();
        self.markers.set(parse_markers(&core.markers_json()));
        if removed > 0 {
            self.status.set(format!("MARKERS CLEARED · {removed}"));
            true
        } else {
            self.status.set("NO MARKERS TO CLEAR".to_owned());
            true
        }
    }

    /// Adds a marker at the current playhead with the next free id and
    /// a default name/color (Shift+M / Arrange menu), then republishes
    /// the marker mirror and reports the new marker.
    fn add_marker_at_playhead_action(&self) -> bool {
        let Some(core) = &self.core else {
            self.set_transport_feedback("Add marker FAILED".to_owned());
            return false;
        };
        let next_id = self
            .markers
            .get()
            .iter()
            .map(|marker| marker.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let beat = self.playhead_beats.get();
        let name = format!("Marker {next_id}");
        if core.upsert_marker(next_id, &name, f64::from(beat), "#646496") {
            self.markers.set(parse_markers(&core.markers_json()));
            self.status
                .set(format!("MARKER ADDED · {name} @ {beat:.2}"));
            true
        } else {
            self.set_transport_feedback("Add marker FAILED".to_owned());
            false
        }
    }

    /// Marker navigation (Ctrl/Cmd+Left/Right, Arrange menu): moves the
    /// playhead to the previous/next marker strictly before/after the
    /// current beat, sorted by beat. Reports when no marker lies that
    /// way instead of moving silently.
    fn jump_to_adjacent_marker_action(&self, direction: i32) -> bool {
        let markers = self.markers.get();
        let Some(core) = &self.core else { return false };
        let current = f64::from(self.playhead_beats.get());
        let mut sorted: Vec<_> = markers.iter().collect();
        sorted.sort_by(|a, b| {
            a.beat
                .partial_cmp(&b.beat)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.id.cmp(&b.id))
        });
        let target = if direction > 0 {
            sorted
                .iter()
                .find(|marker| f64::from(marker.beat) > current + 1.0e-4)
        } else {
            sorted
                .iter()
                .rev()
                .find(|marker| f64::from(marker.beat) < current - 1.0e-4)
        };
        match target {
            Some(marker) => {
                let beat = f64::from(marker.beat);
                core.set_playhead(core.beats_to_samples(beat));
                self.playhead_beats.set(marker.beat);
                self.status.set(format!("MARKER {}", marker.label.trim()));
                true
            }
            None => {
                self.status.set(
                    if direction > 0 {
                        "NO NEXT MARKER"
                    } else {
                        "NO PREVIOUS MARKER"
                    }
                    .to_owned(),
                );
                false
            }
        }
    }

    /// Sets the cycle range to the selected clip's span and enables the
    /// loop (Shift+L / Arrange menu), using the Core cycle range setter
    /// so the transport loop brace follows the clip exactly.
    /// Bounding beat span of the effective clip selection, or None when
    /// nothing is selected.
    /// Bounds of the current keyboard selection for cycle / marker range
    /// actions: selected MIDI notes on the piano track, selected automation
    /// points in ARRANGE automation mode, or selected clips otherwise.
    fn selection_bounds_for_range(&self) -> Result<(f32, f32), &'static str> {
        match self.workspace_screen.get().as_str() {
            "MIDI" => {
                let track_id = self.piano_track.get();
                if track_id == 0 {
                    return Err("No note selected");
                }
                let indexes = self.keyboard_effective_selected_notes();
                let notes = self.piano_notes.get();
                let mut bounds: Option<(f32, f32)> = None;
                for index in indexes {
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
                let (start, mut end) = bounds.ok_or("No note selected")?;
                if end <= start + 1.0e-4 {
                    end = start + 0.25;
                }
                Ok((start.max(0.0), end.max(0.0)))
            }
            "ARRANGE" if self.auto_mode.get() => {
                let effective =
                    effective_auto_points(self.auto_point.get(), &self.auto_points.get());
                if effective.is_empty() {
                    return Err("No automation point selected");
                }
                let track_id = self.auto_track.get();
                let lane = self.auto_lane.get();
                let tracks = self.tracks.get();
                let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
                    return Err("No automation lane selected");
                };
                let points: &[crate::ui_shared::arrange_model::AutomationPoint] = match lane {
                    0 => &track.volume_automation,
                    1 => &track.pan_automation,
                    lane_index => match track.plugin_automation.get((lane_index - 2) as usize) {
                        Some(lane_data) => &lane_data.points,
                        None => return Err("No automation lane selected"),
                    },
                };
                let mut bounds: Option<(f32, f32)> = None;
                for index in effective {
                    let Some(point) = points.get(index) else {
                        continue;
                    };
                    bounds = Some(match bounds {
                        Some((lo, hi)) => (lo.min(point.beat), hi.max(point.beat)),
                        None => (point.beat, point.beat),
                    });
                }
                let (start, mut end) = bounds.ok_or("No automation point selected")?;
                if end <= start + 1.0e-4 {
                    let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                    end = start + step;
                }
                Ok((start.max(0.0), end.max(0.0)))
            }
            _ => self
                .selected_clip_bounds()
                .ok_or("No clip selected")
                .map(|(start, end)| (start.max(0.0), end.max(0.0))),
        }
    }

    fn selected_clip_bounds(&self) -> Option<(f32, f32)> {
        let effective = self.effective_selected_clips();
        if effective.is_empty() {
            return None;
        }
        self.tracks.with(|tracks| {
            let mut bounds: Option<(f32, f32)> = None;
            for (track_id, clip_id) in &effective {
                let Some(clip) = tracks
                    .iter()
                    .find(|track| track.id == *track_id)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == *clip_id))
                else {
                    continue;
                };
                let start = clip.start_beat;
                let end = clip.start_beat + clip.length_beats;
                bounds = Some(match bounds {
                    Some((lo, hi)) => (lo.min(start), hi.max(end)),
                    None => (start, end),
                });
            }
            bounds
        })
    }

    /// Ctrl/Cmd+Alt+L / Edit menu: toggles the arrangement edit lock and
    /// reports ARRANGE LOCKED/UNLOCKED while bumping the layout repaint.
    fn toggle_arrange_lock_keyboard(&self) -> bool {
        let next = !self.arrange_locked.get();
        self.arrange_locked.set(next);
        self.dirty_layout
            .set(self.dirty_layout.get().wrapping_add(1));
        self.status.set(
            if next {
                "ARRANGE LOCKED"
            } else {
                "ARRANGE UNLOCKED"
            }
            .to_owned(),
        );
        true
    }
}
