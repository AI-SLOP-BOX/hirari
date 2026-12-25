//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    /// Deletes the whole automation-point selection (primary plus
    /// Shift-marquee extras) from the active lane in ONE undo
    /// transaction, packed through `pack_automation_points` so survivor
    /// curves round-trip (F1). Shared by the DEL PT button below (which
    /// cannot borrow the app) and the group-delete tests. Returns true
    /// only when the delete applied and its undo commit ended; the
    /// selection is cleared after a transaction attempt, mirroring the
    /// single-point button this extends.
    pub(in crate::ameui) fn delete_selected_auto_points(
        core: &HirariCore,
        tracks_state: &State<Vec<ArrangeTrack>>,
        point_state: &State<Option<usize>>,
        points_state: &State<Vec<usize>>,
        track_state: &State<u32>,
        lane_state: &State<u32>,
        feedback: &State<Option<String>>,
    ) -> bool {
        let effective = effective_auto_points(point_state.get(), &points_state.get());
        if effective.is_empty() {
            return false;
        }
        let tracks = tracks_state.get();
        let track_id = track_state.get();
        let lane = lane_state.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            return false;
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
            0 => track.volume_automation.clone(),
            1 => track.pan_automation.clone(),
            lane_index => {
                let Some(plugin_lane_data) = track.plugin_automation.get((lane_index - 2) as usize)
                else {
                    return false;
                };
                plugin_lane = Some((plugin_lane_data.plugin_index, plugin_lane_data.parameter_id));
                plugin_lane_data.points.clone()
            }
        };
        let before_len = points.len();
        let points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = points
            .into_iter()
            .enumerate()
            .filter(|(index, _)| !effective.contains(index))
            .map(|(_, point)| point)
            .collect();
        if points.len() == before_len {
            return false;
        }
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Edit Automation");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        let mut committed = false;
        if engine_checked(accepted, "Automation edit", |msg| feedback.set(Some(msg))) {
            committed = end_undo_checked(core, "Automation edit", |msg| feedback.set(Some(msg)));
            tracks_state.set(HirariAmeApp::read_arrange_tracks(core));
        } else {
            abort_undo_checked(core, "Automation edit", |msg| {
                let current = feedback.get();
                feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
        }
        point_state.set(None);
        points_state.set(Vec::new());
        committed
    }

    /// Applies an affine transform (`value * scale + offset`) to the
    /// selected automation points of the active lane in one undo
    /// transaction, clamping each lane to its real value range
    /// (volume 0..=2, pan -1..=1, track delay / plug-in 0..=1).
    pub(in crate::ameui) fn transform_selected_auto_points(
        core: &HirariCore,
        tracks_state: &State<Vec<ArrangeTrack>>,
        point_state: &State<Option<usize>>,
        points_state: &State<Vec<usize>>,
        track_state: &State<u32>,
        lane_state: &State<u32>,
        locked_state: &State<bool>,
        feedback: &State<Option<String>>,
        scale: f32,
        offset: f32,
    ) -> bool {
        if locked_state.get() {
            feedback.set(Some("Arrange is locked".to_owned()));
            return false;
        }
        if !scale.is_finite() || !offset.is_finite() {
            return false;
        }
        let effective = effective_auto_points(point_state.get(), &points_state.get());
        if effective.is_empty() {
            return false;
        }
        let tracks = tracks_state.get();
        let track_id = track_state.get();
        let lane = lane_state.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            return false;
        };
        let (lower, upper) = match lane {
            0 => (0.0f32, 2.0f32),
            1 => (-1.0f32, 1.0f32),
            _ => (0.0f32, 1.0f32),
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let mut points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
            0 => track.volume_automation.clone(),
            1 => track.pan_automation.clone(),
            lane_index => {
                let Some(plugin_lane_data) = track.plugin_automation.get((lane_index - 2) as usize)
                else {
                    return false;
                };
                plugin_lane = Some((plugin_lane_data.plugin_index, plugin_lane_data.parameter_id));
                plugin_lane_data.points.clone()
            }
        };
        if effective.iter().any(|index| *index >= points.len()) {
            return false;
        }
        for index in &effective {
            let Some(point) = points.get_mut(*index) else {
                return false;
            };
            point.value = (point.value * scale + offset).clamp(lower, upper);
        }
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
        core.begin_undo_transaction("Edit Automation");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(track_id, lane, native)
        };
        let mut committed = false;
        if engine_checked(accepted, "Automation edit", |msg| feedback.set(Some(msg))) {
            committed = end_undo_checked(core, "Automation edit", |msg| feedback.set(Some(msg)));
            tracks_state.set(HirariAmeApp::read_arrange_tracks(core));
            if committed {
                feedback.set(Some(if offset != 0.0 {
                    format!("AUTOMATION TRIM {offset:+.2}")
                } else {
                    format!("AUTOMATION SCALE {scale:.2}x")
                }));
            }
        } else {
            abort_undo_checked(core, "Automation edit", |msg| {
                let current = feedback.get();
                feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
        }
        committed
    }

    /// Clears every point from the active automation lane (the
    /// `auto_track` / `auto_lane` pair DEL PT and CURVE already scope
    /// to) in ONE undo transaction: an empty pack through
    /// `set_automation_data` / `set_plugin_automation` is the core's
    /// lane-clear form, so no point selection is required. The lock
    /// refusal is honest like the keyboard Delete and piano SPLIT
    /// precedents — the CLEAR button stays clickable while locked and
    /// this handler reports `Arrange is locked` without mutating or
    /// consuming the selection — while an already-empty lane refuses
    /// before any transaction, minting no undo entry. After a
    /// transaction attempt the point selection is cleared (DEL PT
    /// parity), since every index into the lane is stale once it is
    /// empty or the commit failed. Returns true only when the clear
    /// applied and its undo commit ended.
    pub(in crate::ameui) fn clear_active_auto_lane(
        core: &HirariCore,
        tracks_state: &State<Vec<ArrangeTrack>>,
        point_state: &State<Option<usize>>,
        points_state: &State<Vec<usize>>,
        track_state: &State<u32>,
        lane_state: &State<u32>,
        locked_state: &State<bool>,
        feedback: &State<Option<String>>,
    ) -> bool {
        if locked_state.get() {
            feedback.set(Some("Arrange is locked".to_owned()));
            return false;
        }
        let tracks = tracks_state.get();
        let track_id = track_state.get();
        let lane = lane_state.get();
        let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
            feedback.set(Some("No automation lane to clear".to_owned()));
            return false;
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let points_len = match lane {
            0 => track.volume_automation.len(),
            1 => track.pan_automation.len(),
            lane_index => {
                let Some(plugin_lane_data) = track.plugin_automation.get((lane_index - 2) as usize)
                else {
                    feedback.set(Some("No automation lane to clear".to_owned()));
                    return false;
                };
                plugin_lane = Some((plugin_lane_data.plugin_index, plugin_lane_data.parameter_id));
                plugin_lane_data.points.len()
            }
        };
        if points_len == 0 {
            feedback.set(Some("Automation lane is already empty".to_owned()));
            return false;
        }
        core.begin_undo_transaction("Edit Automation");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(track_id, plugin_index, parameter_id, Vec::new())
        } else {
            core.set_automation_data(track_id, lane, Vec::new())
        };
        let mut committed = false;
        if engine_checked(accepted, "Automation edit", |msg| feedback.set(Some(msg))) {
            committed = end_undo_checked(core, "Automation edit", |msg| feedback.set(Some(msg)));
            tracks_state.set(HirariAmeApp::read_arrange_tracks(core));
            if committed {
                feedback.set(Some("Automation lane cleared".to_owned()));
            }
        } else {
            abort_undo_checked(core, "Automation edit", |msg| {
                let current = feedback.get();
                feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
        }
        point_state.set(None);
        points_state.set(Vec::new());
        committed
    }

    pub(crate) fn arrange_toolbar_view(&self, width: u32) -> View {
        let snap_state = self.arrange_snap_division.clone();
        let snap_layout = self.dirty_layout.clone();
        let snap = SelectView::new(
            (snap_state.get() as u32).to_string(),
            SNAP_DIVISIONS
                .into_iter()
                .map(|value| {
                    SelectOption::new((value as u32).to_string(), format!("1/{}", value as u32))
                })
                .collect::<Vec<_>>(),
        )
        .action_id("arrange.snap")
        .on_change(move |value| {
            if let Ok(division) = value.parse::<f32>() {
                snap_state.set(division);
                snap_layout.set(snap_layout.get().wrapping_add(1));
            }
        });
        let lock_state = self.arrange_locked.clone();
        let lock_layout = self.dirty_layout.clone();
        let locked = self.arrange_locked.get();
        let lock_button = ButtonView::new(if locked { "UNLOCK" } else { "LOCK" })
            .content(icons::sized_icon("lock", 15))
            .small()
            .tooltip(if locked {
                "Unlock arrangement"
            } else {
                "Lock arrangement"
            })
            .action_id("arrange.lock_toggle")
            .secondary()
            .on_press(move |_| {
                lock_state.set(!lock_state.get());
                lock_layout.set(lock_layout.get().wrapping_add(1));
            });
        let lock_button = if locked {
            lock_button.primary()
        } else {
            lock_button.secondary()
        };
        let auto_on = self.auto_mode.get();
        // Lane cycling covers volume, pan, then every persisted
        // plugin-parameter lane (2+), so the AUTO tool edits what exists.
        let auto_lane_state = self.auto_lane.clone();
        let auto_lane_layout = self.dirty_layout.clone();
        let auto_lane_label = match self.auto_lane.get() {
            0 => "VOL".to_owned(),
            1 => "PAN".to_owned(),
            lane => format!("PL{}", lane - 2),
        };
        let auto_lane_count = self
            .tracks
            .get()
            .iter()
            .map(|track| 2 + track.plugin_automation.len())
            .max()
            .unwrap_or(2) as u32;
        let auto_lane_button = ButtonView::new(auto_lane_label.clone())
            .content(View::Text(auto_lane_label).font_size(10))
            .small()
            .tooltip("Switch automation lane (VOL / PAN / plugin lanes)")
            .action_id("arrange.auto_lane")
            .secondary()
            .on_press(move |_| {
                auto_lane_state.set((auto_lane_state.get() + 1) % auto_lane_count.max(2));
                auto_lane_layout.set(auto_lane_layout.get().wrapping_add(1));
            });
        let auto_del_core = self.core.clone();
        let auto_del_tracks = self.tracks.clone();
        let auto_del_point = self.auto_point.clone();
        let auto_del_points = self.auto_points.clone();
        let auto_del_track = self.auto_track.clone();
        let auto_del_lane = self.auto_lane.clone();
        let auto_del_locked = self.arrange_locked.clone();
        let auto_del_feedback = self.transport_feedback.clone();
        let auto_del_button = ButtonView::new("DEL PT")
            .content(icons::sized_icon("delete", 15))
            .small()
            .tooltip("Delete selected automation points")
            .action_id("arrange.auto_delete_point")
            .secondary()
            .on_press(move |_| {
                if auto_del_locked.get() {
                    return;
                }
                let Some(core) = &auto_del_core else { return };
                // Group-aware: primary plus marquee extras delete in
                // one transaction (see `delete_selected_auto_points`).
                let _ = HirariAmeApp::delete_selected_auto_points(
                    core,
                    &auto_del_tracks,
                    &auto_del_point,
                    &auto_del_points,
                    &auto_del_track,
                    &auto_del_lane,
                    &auto_del_feedback,
                );
            });
        let auto_curve_core = self.core.clone();
        let auto_curve_tracks = self.tracks.clone();
        let auto_curve_point = self.auto_point.clone();
        let auto_curve_track = self.auto_track.clone();
        let auto_curve_lane = self.auto_lane.clone();
        let auto_curve_locked = self.arrange_locked.clone();
        let auto_curve_feedback = self.transport_feedback.clone();
        let auto_curve_button = ButtonView::new("Curve")
            .content(View::Text("CURVE".to_owned()).font_size(10))
            .small()
            .tooltip(
                "Cycle selected automation point curve shape (Shortcut / Linear / Step / Bezier)",
            )
            .action_id("arrange.auto_curve_cycle")
            .secondary()
            .on_press(move |_| {
                if auto_curve_locked.get() {
                    return;
                }
                let Some(core) = &auto_curve_core else { return };
                let Some(index) = auto_curve_point.get() else {
                    return;
                };
                let tracks = auto_curve_tracks.get();
                let track_id = auto_curve_track.get();
                let lane = auto_curve_lane.get();
                let Some(track) = tracks.iter().find(|track| track.id == track_id) else {
                    return;
                };
                let mut plugin_lane: Option<(u32, u32)> = None;
                let mut points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match lane {
                    0 => track.volume_automation.clone(),
                    1 => track.pan_automation.clone(),
                    lane_index => {
                        let Some(plugin_lane_data) =
                            track.plugin_automation.get((lane_index - 2) as usize)
                        else {
                            return;
                        };
                        plugin_lane =
                            Some((plugin_lane_data.plugin_index, plugin_lane_data.parameter_id));
                        plugin_lane_data.points.clone()
                    }
                };
                let Some(point) = points.get_mut(index) else {
                    return;
                };
                point.curve = crate::ui_shared::arrange_model::cycle_curve(point.curve);
                let shape_name = crate::ui_shared::arrange_model::curve_shape_name(point.curve);
                let native =
                    crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
                        core.beats_to_samples(beat) as f64
                    });
                core.begin_undo_transaction("Edit Automation");
                let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
                    core.set_plugin_automation(track_id, plugin_index, parameter_id, native)
                } else {
                    core.set_automation_data(track_id, lane, native)
                };
                if engine_checked(accepted, "Automation edit", |msg| {
                    auto_curve_feedback.set(Some(msg))
                }) {
                    let _ended = end_undo_checked(core, "Automation edit", |msg| {
                        auto_curve_feedback.set(Some(msg))
                    });
                    auto_curve_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                    auto_curve_feedback.set(Some(format!("Automation curve: {shape_name}")));
                } else {
                    abort_undo_checked(core, "Automation edit", |msg| {
                        let current = auto_curve_feedback.get();
                        auto_curve_feedback.set(Some(match current {
                            Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                            None => msg,
                        }));
                    });
                }
            });
        let auto_clear_core = self.core.clone();
        let auto_clear_tracks = self.tracks.clone();
        let auto_clear_point = self.auto_point.clone();
        let auto_clear_points = self.auto_points.clone();
        let auto_clear_track = self.auto_track.clone();
        let auto_clear_lane = self.auto_lane.clone();
        let auto_clear_locked = self.arrange_locked.clone();
        let auto_clear_feedback = self.transport_feedback.clone();
        // Disabled only when the active lane (auto_track / auto_lane,
        // the DEL PT scope) holds no points; while locked it stays
        // clickable so the handler can refuse honestly with feedback
        // (the piano SPLIT precedent) instead of a dead click.
        let auto_clear_lane_empty = self
            .tracks
            .get()
            .iter()
            .find(|track| track.id == self.auto_track.get())
            .map(|track| match self.auto_lane.get() {
                0 => track.volume_automation.is_empty(),
                1 => track.pan_automation.is_empty(),
                lane_index => track
                    .plugin_automation
                    .get((lane_index - 2) as usize)
                    .map(|lane| lane.points.is_empty())
                    .unwrap_or(true),
            })
            .unwrap_or(true);
        let auto_clear_button = ButtonView::new("CLEAR")
            .content(View::Text("CLEAR".to_owned()).font_size(10))
            .small()
            .tooltip("Clear all points from the active automation lane (one undo entry)")
            .action_id("arrange.auto_clear_lane")
            .secondary()
            .disabled(auto_clear_lane_empty)
            .on_press(move |_| {
                let Some(core) = &auto_clear_core else { return };
                let _ = HirariAmeApp::clear_active_auto_lane(
                    core,
                    &auto_clear_tracks,
                    &auto_clear_point,
                    &auto_clear_points,
                    &auto_clear_track,
                    &auto_clear_lane,
                    &auto_clear_locked,
                    &auto_clear_feedback,
                );
            });
        let transform_control = |label: &'static str,
                                 action: &'static str,
                                 tooltip: &'static str,
                                 scale: f32,
                                 offset: f32|
         -> View {
            let transform_core = self.core.clone();
            let transform_tracks = self.tracks.clone();
            let transform_point = self.auto_point.clone();
            let transform_points = self.auto_points.clone();
            let transform_track = self.auto_track.clone();
            let transform_lane = self.auto_lane.clone();
            let transform_locked = self.arrange_locked.clone();
            let transform_feedback = self.transport_feedback.clone();
            let no_selection = self.auto_point.get().is_none() && self.auto_points.get().is_empty();
            ButtonView::new(label)
                .content(View::Text(label.to_owned()).font_size(10))
                .small()
                .tooltip(tooltip)
                .action_id(action)
                .secondary()
                .disabled(no_selection)
                .on_press(move |_| {
                    let Some(core) = &transform_core else { return };
                    let _ = HirariAmeApp::transform_selected_auto_points(
                        core,
                        &transform_tracks,
                        &transform_point,
                        &transform_points,
                        &transform_track,
                        &transform_lane,
                        &transform_locked,
                        &transform_feedback,
                        scale,
                        offset,
                    );
                })
                .into()
        };
        let auto_trim_up = transform_control(
            "V+",
            "arrange.auto_trim_up",
            "Shift selected automation values up by 0.05 (clamped to the lane range)",
            1.0,
            0.05,
        );
        let auto_trim_down = transform_control(
            "V-",
            "arrange.auto_trim_down",
            "Shift selected automation values down by 0.05 (clamped to the lane range)",
            1.0,
            -0.05,
        );
        let auto_scale_up = transform_control(
            "S+",
            "arrange.auto_scale_up",
            "Scale selected automation values up by 1.10",
            1.10,
            0.0,
        );
        let auto_scale_down = transform_control(
            "S-",
            "arrange.auto_scale_down",
            "Scale selected automation values down by 0.90",
            0.90,
            0.0,
        );
        let mut toolbar_items = Vec::new();
        let active_tool = self.arrange_tool.get();
        for (tool, label, glyph) in [
            (0, "Select clips", "select"),
            (1, "Draw MIDI notes", "pencil"),
            (2, "Split audio clips", "scissors"),
            (3, "Duplicate clips", "duplicate"),
            (4, "Link clips", "link"),
            (5, "Edit automation points", "automation"),
            (6, "Mute clips", "mute"),
            (7, "Lock clips", "lock"),
            (8, "Warp markers", "pitch"),
        ] {
            let tool_state = self.arrange_tool.clone();
            let auto_state = self.auto_mode.clone();
            let dirty_layout = self.dirty_layout.clone();
            let button = ButtonView::new(label)
                .content(icons::sized_icon(glyph, 18))
                .small()
                .tooltip(label)
                .action_id(format!("arrange.tool.{tool}"))
                .on_press(move |_| {
                    tool_state.set(tool);
                    auto_state.set(tool == 5);
                    dirty_layout.set(dirty_layout.get().wrapping_add(1));
                });
            let button = if (tool == 5 && auto_on) || (tool != 5 && tool == active_tool) {
                button.primary()
            } else {
                button.ghost()
            };
            toolbar_items.push(View::from(button).frame(Some(28), Some(32)));
        }
        let grid_state = self.arrange_grid_visible.clone();
        let grid_layout = self.dirty_layout.clone();
        let grid_visible = grid_state.get();
        let grid_button = ButtonView::new("Grid")
            .content(icons::sized_icon("grid", 16))
            .tooltip(if grid_visible {
                "Hide arrangement grid"
            } else {
                "Show arrangement grid"
            })
            .action_id("arrange.grid_toggle")
            .small()
            .on_press(move |_| {
                grid_state.set(!grid_visible);
                grid_layout.set(grid_layout.get().wrapping_add(1));
            });
        let grid_button = if grid_visible {
            grid_button.secondary()
        } else {
            grid_button.ghost()
        };
        let section_core = self.core.clone();
        let section_locked = self.arrange_locked.clone();
        let section_start = self.cycle_start_beats.clone();
        let section_end = self.cycle_end_beats.clone();
        let loop_enabled = self.loop_enabled.clone();
        let feedback = self.transport_feedback.clone();
        let section = SelectView::new(
            "section",
            [
                ("section", "Sections"),
                ("move", "Move cycle range right"),
                ("repeat", "Repeat cycle range"),
                ("copy", "Duplicate cycle range"),
                ("delete", "Delete cycle range"),
                ("bake", "Bake named sections to end"),
                ("replace", "Bake sections and remove sources"),
            ]
            .into_iter()
            .map(|(id, label)| SelectOption::new(id, label))
            .collect::<Vec<_>>(),
        )
        .action_id("arrange.section")
        .disabled(locked)
        .on_change(move |command| {
            let Some(core) = &section_core else { return };
            if command == "section" || section_locked.get() {
                return;
            }
            let start = f64::from(section_start.get());
            let end = f64::from(section_end.get());
            let message = if command == "bake" || command == "replace" {
                let written = if command == "replace" {
                    core.arranger_flatten_in_place()
                } else {
                    core.arranger_flatten()
                };
                if written > 0 {
                    format!("Baked {written} regions")
                } else {
                    "Could not bake the named sections".to_owned()
                }
            } else if end <= start {
                "Set a cycle range before editing a section".to_owned()
            } else {
                match command.as_str() {
                    "move" if core.arranger_section_move(start, end, end - start) => {
                        let new_end = end + (end - start);
                        if core.set_cycle_range(
                            core.beats_to_samples(end),
                            core.beats_to_samples(new_end),
                            loop_enabled.get(),
                        ) {
                            section_start.set(end as f32);
                            section_end.set(new_end as f32);
                        }
                        "Section moved right".to_owned()
                    }
                    "repeat" if core.arranger_section_repeat(start, end, 2) > 0 => {
                        "Section repeated".to_owned()
                    }
                    "copy" if core.arranger_section_copy(start, end, end) > 0 => {
                        "Section duplicated".to_owned()
                    }
                    "delete" if core.arranger_section_delete(start, end) => {
                        "Section deleted".to_owned()
                    }
                    _ => "Could not edit this section; check crossing or locked regions".to_owned(),
                }
            };
            feedback.set(Some(message));
        });

        toolbar_items.extend([
            View::Spacer.frame(Some(4), None),
            View::from(snap).frame(Some(144), Some(30)),
            View::from(grid_button).frame(Some(27), Some(32)),
            View::from(lock_button).frame(Some(27), Some(32)),
        ]);
        if width >= 620 || !auto_on {
            toolbar_items.push(View::from(section).frame(Some(144), Some(30)));
        }
        if width >= 620 || auto_on {
            toolbar_items
                .push(View::from(auto_lane_button.disabled(!auto_on)).frame(Some(39), Some(32)));
        }
        const AUTO_MODES: [&str; 5] = ["READ", "WRITE", "TOUCH", "LATCH", "AUTO-PUNCH"];
        let auto_mode_state = self.auto_record_mode.clone();
        let auto_mode_core = self.core.clone();
        let auto_mode_status = self.status.clone();
        let auto_mode_label = format!("AUTO {}", AUTO_MODES[auto_mode_state.get().min(4) as usize]);
        let auto_mode_button = ButtonView::new(auto_mode_label.clone())
            .content(View::Text(auto_mode_label).font_size(10))
            .small()
            .tooltip("Automation record mode (Read / Write / Touch / Latch / AutoPunch)")
            .action_id("arrange.auto_record_mode")
            .secondary()
            .on_press(move |_| {
                let next = (auto_mode_state.get() + 1) % 5;
                // Missing engine (init-failed run): report like a
                // core refusal instead of a silent dead click; the
                // local mode does not advance either way.
                let Some(core) = &auto_mode_core else {
                    auto_mode_status.set("AUTO MODE REJECTED".to_owned());
                    return;
                };
                if core.set_automation_record_mode(next) {
                    auto_mode_state.set(next);
                    auto_mode_status.set(format!("AUTO {}", AUTO_MODES[next as usize]));
                } else {
                    auto_mode_status.set("AUTO MODE REJECTED".to_owned());
                }
            });
        if width >= 620 || auto_on {
            toolbar_items.push(View::from(auto_mode_button).frame(Some(96), Some(32)));
        }
        let delete = if auto_on {
            auto_del_button.disabled(
                (self.auto_point.get().is_none() && self.auto_points.get().is_empty()) || locked,
            )
        } else {
            ButtonView::new("Delete selected clip")
                .content(icons::centered_button_icon("delete", 27, 32))
                .small()
                .secondary()
                .tooltip("Delete selected clip (Delete)")
                .action_id("arrange.delete_clip")
                .disabled(!self.can_delete_arrange_clip())
        };
        if auto_on {
            toolbar_items.push(
                View::from(auto_curve_button.disabled(self.auto_point.get().is_none() || locked))
                    .frame(Some(39), Some(32)),
            );
            toolbar_items.push(View::from(auto_clear_button).frame(Some(44), Some(32)));
            toolbar_items.push(auto_trim_up.frame(Some(27), Some(32)));
            toolbar_items.push(auto_trim_down.frame(Some(27), Some(32)));
            toolbar_items.push(auto_scale_up.frame(Some(27), Some(32)));
            toolbar_items.push(auto_scale_down.frame(Some(27), Some(32)));
        }
        toolbar_items.push(View::from(delete).frame(Some(27), Some(32)));
        // Reserve the full select widths (snap 144 + section 144) and
        // the fixed toolbar buttons; the overview takes what remains
        // instead of overflowing the row (audit: 73px past the chart).
        let overview_width = width.saturating_sub(834).min(280);
        if overview_width >= 100 {
            toolbar_items.push(View::Spacer);
            toolbar_items
                .push(View::canvas("arrange_overview").frame(Some(overview_width), Some(32)));
        }
        View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 3,
            children: toolbar_items,
        }
        .padding_insets(ame_ui::view::EdgeInsets {
            top: 4,
            right: 6,
            bottom: 4,
            left: 6,
        })
    }
}

#[cfg(test)]
mod clear_lane_button_tests {
    use super::*;

    /// One audio track with two volume points, in AUTO mode on lane 0
    /// with the first point selected — the locked-click fixture for
    /// the CLEAR button (the unlocked click-through lives in
    /// `canvas_impl`'s automation gesture tests).
    fn locked_clear_fixture() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value) in [(0.0, 0.75), (2.0, 1.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, 0.0]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.workspace_screen.set("ARRANGE".to_owned());
        app.show_genesis.set(false);
        app.auto_mode.set(true);
        app.auto_lane.set(0);
        app.refresh_arrange_state(&core);
        app.auto_track.set(track);
        app.auto_point.set(Some(0));
        (app, core, track)
    }

    fn volume_len(core: &HirariCore, track: u32) -> usize {
        HirariAmeApp::read_arrange_tracks(core)
            .iter()
            .find(|item| item.id == track)
            .expect("seeded track must mirror")
            .volume_automation
            .len()
    }

    #[test]
    fn clear_lane_button_click_while_locked_refuses_honestly() {
        let (app, core, track) = locked_clear_fixture();
        assert_eq!(volume_len(&core, track), 2);
        app.arrange_locked.set(true);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        // The button stays enabled while locked (disabled only on an
        // empty lane), so the click must reach the handler and be
        // refused there with feedback — never a silent dead click or
        // a false success.
        let clear = harness
            .find_button_by_action("arrange.auto_clear_lane")
            .expect("clear-lane button must paint in AUTO mode");
        assert!(harness.click_button(clear).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(
            volume_len(&core, track),
            2,
            "a locked clear must not touch the lane"
        );
        assert_eq!(
            harness.app().auto_point.get(),
            Some(0),
            "a lock refusal must retain the selection"
        );
    }

    #[test]
    fn auto_record_mode_button_reports_missing_engine() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                // Engine-init-failed run mode: the button still
                // paints, so a missing core must report like a core
                // refusal instead of dead-clicking silently.
                app.core = None;
                app.workspace_screen.set("ARRANGE".to_owned());
                app.show_genesis.set(false);
                app.auto_mode.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1586,
                        height: 984,
                    },
                )
                .unwrap();
                harness.app().status.set("IDLE".to_owned());
                let button = harness
                    .find_button_by_action("arrange.auto_record_mode")
                    .expect("auto record mode button must paint in AUTO mode");
                assert!(harness.click_button(button).unwrap());
                assert_eq!(harness.app().status.get(), "AUTO MODE REJECTED");
                assert_eq!(
                    harness.app().auto_record_mode.get(),
                    0,
                    "a missing engine must not advance the local mode"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[cfg(test)]
    mod auto_transform_tests {
        use super::*;

        fn volume_values(core: &HirariCore, track: u32) -> Vec<f32> {
            HirariAmeApp::read_arrange_tracks(core)
                .iter()
                .find(|item| item.id == track)
                .expect("track must mirror")
                .volume_automation
                .iter()
                .map(|point| point.value)
                .collect()
        }

        #[test]
        fn auto_transform_buttons_trim_scale_and_undo_the_selection() {
            let context = ame_ui::app::StateContext::default();
            let mut app = create_app(&context, None, None);
            let core = app.core.clone().expect("offline engine");
            let track = core.add_audio_track();
            assert_ne!(track, 0);
            let mut native = Vec::new();
            for (beat, value) in [(0.0f64, 0.75f32), (2.0, 1.0), (4.0, 0.5)] {
                native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value as f64, 0.0]);
            }
            assert!(core.set_automation_data(track, 0, native));
            app.workspace_screen.set("ARRANGE".to_owned());
            app.show_genesis.set(false);
            app.auto_mode.set(true);
            app.auto_lane.set(0);
            app.refresh_arrange_state(&core);
            app.auto_track.set(track);
            app.auto_point.set(Some(1));
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1900,
                    height: 984,
                },
            )
            .unwrap();

            let trim_up = harness
                .find_button_by_action("arrange.auto_trim_up")
                .expect("value up button must paint");
            assert!(harness.click_button(trim_up).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("AUTOMATION TRIM +0.05")
            );
            let values = volume_values(&core, track);
            assert!((values[1] - 1.05).abs() < 1.0e-5, "values {values:?}");
            assert!((values[0] - 0.75).abs() < 1.0e-5);
            assert!((values[2] - 0.5).abs() < 1.0e-5);
            harness.refresh().unwrap();

            // Undo restores all values, then multi-selection scaling down.
            core.undo();
            harness.app().refresh_arrange_state(&core);
            let values = volume_values(&core, track);
            assert!((values[1] - 1.0).abs() < 1.0e-5, "values {values:?}");
            harness.app().auto_point.set(Some(1));
            harness.app().auto_points.set(vec![0, 2]);
            harness.refresh().unwrap();
            let scale_down = harness
                .find_button_by_action("arrange.auto_scale_down")
                .expect("scale down button must paint");
            assert!(harness.click_button(scale_down).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("AUTOMATION SCALE 0.90x")
            );
            let values = volume_values(&core, track);
            assert!((values[0] - 0.675).abs() < 1.0e-5, "values {values:?}");
            assert!((values[1] - 0.9).abs() < 1.0e-5);
            assert!((values[2] - 0.45).abs() < 1.0e-5);
            harness.refresh().unwrap();

            // Volume lane clamps at its 0..=2 range.
            harness.app().auto_point.set(Some(1));
            harness.app().auto_points.set(Vec::new());
            harness.refresh().unwrap();
            let trim_up = harness
                .find_button_by_action("arrange.auto_trim_up")
                .expect("value up button must paint");
            for _ in 0..25 {
                assert!(harness.click_button(trim_up).unwrap());
            }
            let values = volume_values(&core, track);
            assert!((values[1] - 2.0).abs() < 1.0e-5, "values {values:?}");
        }
    }
}
