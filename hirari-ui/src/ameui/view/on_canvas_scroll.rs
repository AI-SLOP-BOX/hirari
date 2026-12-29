
impl HirariAmeApp {



    fn __app_on_canvas_scroll(&mut self, canvas_id: &str, event: CanvasScrollEvent) -> bool {
        if self.project_transition_active() {
            return false;
        }
        if canvas_id == "eq_dock" {
            return self.on_eq_dock_scroll(event);
        }
        if canvas_id == "piano" || canvas_id == "notation" {
            let zoom = event.modifiers.control || event.modifiers.super_key;
            let status = if canvas_id == "piano" {
                if zoom {
                    let span =
                        crate::ameui::shell::draw_piano::piano_view_step_zoom(event.delta_y < 0.0);
                    Some(format!("PIANO ZOOM {span:.0} BEATS"))
                } else {
                    let geometry = self.piano_geometry;
                    let delta = if event.delta_x != 0.0 {
                        event.delta_x
                    } else {
                        event.delta_y
                    };
                    if geometry.px_per_beat > 0.0 && delta.is_finite() && delta != 0.0 {
                        let start = crate::ameui::shell::draw_piano::piano_view_scroll_by(
                            -delta / f64::from(geometry.px_per_beat),
                        );
                        Some(format!("PIANO WINDOW FROM {start:.0} BEATS"))
                    } else {
                        None
                    }
                }
            } else if zoom {
                let span = crate::ameui::shell::draw_notation::notation_view_step_zoom(
                    event.delta_y < 0.0,
                );
                Some(format!("SCORE ZOOM {span:.0} BEATS"))
            } else {
                let delta = if event.delta_x != 0.0 {
                    event.delta_x
                } else {
                    event.delta_y
                };
                crate::ameui::shell::draw_notation::notation_view_scroll_wheel(delta)
            };
            if let Some(status) = status {
                self.status.set(status);
                self.dirty_piano.set((
                    self.piano_track.get(),
                    self.dirty_piano.get().1.wrapping_add(1),
                ));
                self.piano_scene_revision
                    .set(self.piano_scene_revision.get().wrapping_add(1));
                return true;
            }
            return false;
        }
        if canvas_id != "arrange" {
            return false;
        }
        let geometry = self.arrange_geometry;
        if geometry.px_per_beat <= 0.0 {
            return false;
        }
        if event.modifiers.control || event.modifiers.super_key {
            // Zoom anchored at the pointer beat, same factor curve as the
            // timeline ruler's wheel handling.
            let factor = (1.0 - event.delta_y / 400.0).clamp(0.25, 4.0) as f32;
            self.zoom_arrange_at(event.x as f32, factor);
        } else {
            if self.arrange_canvas_scrolls
                && !event.modifiers.shift
                && event.delta_y.abs() > event.delta_x.abs()
            {
                // Let the lane viewport consume vertical wheel input when
                // the project has more rows than can be edited at this height.
                return false;
            }
            // Horizontal or Shift-wheel pans time without moving the lanes.
            let timeline_end = self.timeline_end_beats.get();
            let slot_width = (self.arrange_bounds.2 - geometry.header_width).max(0.0);
            let visible = if geometry.px_per_beat > 0.0 {
                f64::from(slot_width / geometry.px_per_beat)
            } else {
                f64::from(timeline_end)
            };
            let max_offset = (f64::from(timeline_end) - visible).max(0.0);
            let delta = if event.delta_x != 0.0 {
                event.delta_x
            } else {
                event.delta_y
            };
            let offset = f64::from(self.arrange_scroll_beats.get())
                - delta / f64::from(geometry.px_per_beat);
            self.arrange_scroll_beats
                .set(offset.clamp(0.0, max_offset) as f32);
        }
        true
    }


    fn __app_on_canvas_gesture(&mut self, canvas_id: &str, event: CanvasGestureEvent) -> bool {
        if self.project_transition_active() {
            return false;
        }
        if canvas_id != "arrange" {
            return false;
        }
        match event.gesture {
            CanvasGestureKind::Pinch { delta, .. } => {
                self.zoom_arrange_at(event.x as f32, (1.0 + delta) as f32);
                true
            }
            CanvasGestureKind::Pan { delta_x, .. } => {
                let px_per_beat = self.arrange_geometry.px_per_beat;
                if px_per_beat > 0.0 {
                    let delta_beats = (delta_x / f64::from(px_per_beat)) as f32;
                    self.arrange_scroll_beats
                        .set((self.arrange_scroll_beats.get() - delta_beats).max(0.0));
                }
                true
            }
            CanvasGestureKind::Rotate { .. } => false,
        }
    }


    fn __app_view(&mut self) -> View {
        #[cfg(test)]
        if let Ok(key) = std::env::var("HIRARI_SHOT_DETACHED_VIEW") {
            if let Some(view) = self.detached_window_view(&key) {
                return view;
            }
        }
        // While a load worker owns the Core, skip building the whole
        // workspace: describe() would read Core state mid-hydration
        // every frame for a tree the overlay immediately covers. The
        // overlay's flex_grow under the definite window shell keeps
        // the scrim and centered card full-window over a Spacer base
        // (verified by the HIRARI_PROJECT_LOAD_SHOT harness test).
        if let Some((path, _)) = self.project_load_request.get() {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "project".to_owned());
            return View::Overlay {
                base: Box::new(View::Spacer),
                foreground: Box::new(View::Center(vec![self.project_load_progress_view(name)])),
                dismiss_action_id: None,
            };
        }
        if let Some((_, generation)) = self.backup_restore_request.get() {
            return View::Overlay {
                base: Box::new(View::Spacer),
                foreground: Box::new(View::Center(vec![
                    self.backup_restore_progress_view(generation)
                ])),
                dismiss_action_id: None,
            };
        }
        let workspace = self.describe();
        if let Some(name) = self.freeze_track_name.get() {
            View::Overlay {
                base: Box::new(workspace),
                foreground: Box::new(View::Center(vec![self.freeze_progress_view(name)])),
                dismiss_action_id: None,
            }
        } else {
            workspace
        }
    }


    /// Redraws canvases only when their inputs changed, using the landed
    /// dirty-canvas API: the waveform always animates (meters), while
    /// arrange/piano replay their cached scenes when idle. Geometry and
    /// scale changes re-record regardless (framework behavior).
    /// Position-aware cursor: resize over Audio/Vocal/Video trim edges,
    /// pointer over clips/notes, default elsewhere. Uses the landed
    /// per-region cursor API (previously a static per-slot icon).
    fn __app_canvas_cursor(&self, canvas_id: &str, x: f64, y: f64) -> Option<ame_ui::CursorIcon> {
        // While loading or freezing, pointer interaction with the
        // workspace is suspended: report the default cursor instead
        // of interactive affordances (grab / resize / pointer)
        // computed from state the user cannot currently act on.
        if self.project_transition_active() || self.freeze_track_name.get().is_some() {
            return None;
        }
        match canvas_id {
            "notation" => None,
            "arrange_overview" => Some(ame_ui::CursorIcon::EwResize),
            "arrange" => {
                if self.move_clip.is_some() {
                    return Some(
                        if self.clip_drop_track(y).is_some() && !self.arrange_locked.get() {
                            ame_ui::CursorIcon::Grabbing
                        } else {
                            ame_ui::CursorIcon::NotAllowed
                        },
                    );
                }
                let geometry = self.arrange_geometry;
                if geometry.lane_height <= 0.0 || (y as f32) < geometry.ruler_height {
                    return None;
                }
                let lane = ((y as f32 - geometry.ruler_height) / geometry.lane_height) as usize;
                let tracks = visible_arrange_tracks(self.tracks.get());
                let track = tracks.get(lane)?;
                if self.arrange_tool.get() == 1 && x >= f64::from(geometry.header_width) {
                    return Some(
                        if !self.arrange_locked.get()
                            && geometry.midi_pencil_pitch(lane, track, y as f32).is_some()
                        {
                            ame_ui::CursorIcon::Crosshair
                        } else {
                            ame_ui::CursorIcon::NotAllowed
                        },
                    );
                }
                let hit = clip_at(&tracks, &geometry, x as f32, y as f32);
                let Some((_, clip_id)) = hit else {
                    return None;
                };
                let clip = track.clips.iter().find(|clip| clip.id == clip_id)?;
                // Locked clips and the global lock only select on
                // Down — never advertise move/trim affordances.
                if clip.locked || self.arrange_locked.get() {
                    return Some(ame_ui::CursorIcon::Pointer);
                }
                // Warp-tool hitpoint fallback: resize over a tick
                // (or for the whole hitpoint drag), matching the
                // 7px grab radius in `hitpoint_down`.
                if self.arrange_tool.get() == 8
                    && (self
                        .warp_working
                        .as_ref()
                        .is_some_and(|drag| drag.hitpoint_mode)
                        || self.hitpoint_tick_at(clip, x))
                {
                    return Some(ame_ui::CursorIcon::EwResize);
                }
                // Non-select tools act on click; trim/move/resize
                // affordances would promise gestures they won't do.
                if self.arrange_tool.get() != 0 {
                    return Some(ame_ui::CursorIcon::Pointer);
                }
                if clip.midi {
                    return Some(if clip.midi_onsets.is_some() {
                        ame_ui::CursorIcon::Grab
                    } else {
                        ame_ui::CursorIcon::Pointer
                    });
                }
                // Fade/gain cursors stay Audio/Vocal-only (matching the
                // draw and hit-test gates); the trim-edge cursor also
                // covers Video lanes, whose edge zones trim.
                if track.kind == "Audio" || track.kind == "Vocal" {
                    let handles_visible = self.selected_clip.get() == Some((track.id, clip.id))
                        || (self.selected_clip.get().is_none()
                            && self.piano_track.get() == track.id);
                    if handles_visible {
                        let (lane_top, lane_height) =
                            geometry.clip_lane(lane, track.has_mixed_clips(), clip.midi);
                        if clip_fade_handle_at(
                            &geometry,
                            lane_top,
                            lane_height,
                            clip,
                            x as f32,
                            y as f32,
                        )
                        .is_some()
                        {
                            return Some(ame_ui::CursorIcon::EwResize);
                        }
                        if clip_gain_handle_at(
                            &geometry,
                            lane_top,
                            lane_height,
                            clip,
                            x as f32,
                            y as f32,
                        ) {
                            return Some(ame_ui::CursorIcon::NsResize);
                        }
                    }
                }
                if (track.kind == "Audio" || track.kind == "Vocal" || track.kind == "Video")
                    && trim_edge_at(&geometry, clip, x as f32).is_some()
                {
                    return Some(ame_ui::CursorIcon::EwResize);
                }
                Some(ame_ui::CursorIcon::Pointer)
            }
            "piano" => {
                let geometry = self.piano_geometry;
                if geometry.px_per_pitch <= 0.0 {
                    return None;
                }
                let track_id = self.piano_track.get();
                let locked = self.arrange_locked.get();
                let notes = self.piano_notes.get();
                let visible: Vec<PianoNote> = notes
                    .iter()
                    .filter(|note| note.track_id == track_id)
                    .cloned()
                    .collect();
                if let Some(index) = note_at(&visible, &geometry, x as f32, y as f32) {
                    if locked {
                        return Some(ame_ui::CursorIcon::Pointer);
                    }
                    let note = &visible[index];
                    let right_edge = geometry.x_for_beat(note.start_beat + note.length_beats);
                    if (x as f32 - right_edge).abs() <= 6.0 {
                        return Some(ame_ui::CursorIcon::EwResize);
                    }
                    return Some(ame_ui::CursorIcon::Pointer);
                }
                if locked {
                    return None;
                }
                // The velocity controller lane owns the bottom strip
                // and rides vertically there.
                let lane_height = f64::from(crate::ameui::shell::draw_piano::PIANO_VELOCITY_LANE)
                    .min(f64::from(self.piano_canvas_height) * 0.4);
                if self.piano_canvas_height > 0.0
                    && y > f64::from(self.piano_canvas_height) - lane_height
                    && y <= f64::from(self.piano_canvas_height)
                {
                    return Some(ame_ui::CursorIcon::NsResize);
                }
                // Empty grid draws a note on Down (the painted hint
                // promises as much): advertise crosshair, not default.
                Some(ame_ui::CursorIcon::Crosshair)
            }
            _ => None,
        }
    }


    /// Declares the arrange/piano elements as screen-reader regions,
    /// using the landed canvas accessibility API (bounds are slot-local,
    /// matching pointer coordinates).
    fn __app_canvas_accessibility_items(&self, canvas_id: &str) -> Vec<CanvasAccessibilityItem> {
        // Nothing to announce mid-hydration: the overlay covers the
        // workspace and the mirrored track/note state is in flight.
        if self.project_transition_active() {
            return Vec::new();
        }
        const MAX_ITEMS: usize = 512;
        match canvas_id {
            "notation" => Vec::new(),
            "arrange" => {
                let geometry = self.arrange_geometry;
                let tracks = visible_arrange_tracks(self.tracks.get());
                let selected = self.selected_clip.get();
                let mut items = Vec::new();
                for (index, track) in tracks.iter().enumerate() {
                    let top = geometry.y_for_lane(index);
                    items.push(CanvasAccessibilityItem {
                        tooltip: None,
                        action: None,
                        label: track.name.clone(),
                        role: CanvasItemRole::Label,
                        x: 0.0,
                        y: top,
                        width: geometry.header_width,
                        height: geometry.lane_height,
                        value: Some(format!("{} · {} clips", track.kind, track.clips.len())),
                        selected: None,
                    });
                    let mixed = track.has_mixed_clips();
                    for clip in &track.clips {
                        if items.len() >= MAX_ITEMS {
                            return items;
                        }
                        let start = geometry.x_for_beat(clip.start_beat);
                        let width = (clip.length_beats * geometry.px_per_beat).max(4.0) - 2.0;
                        let (clip_top, clip_lane_height) =
                            geometry.clip_lane(index, mixed, clip.midi);
                        let height = (clip_lane_height - 4.0).clamp(2.0, 42.0);
                        let y = clip_top + (clip_lane_height - height) / 2.0;
                        items.push(CanvasAccessibilityItem {
                            tooltip: None,
                            action: None,
                            label: if clip.midi {
                                "MIDI clip".to_owned()
                            } else {
                                clip.name.clone()
                            },
                            role: CanvasItemRole::Button,
                            x: start,
                            y,
                            width,
                            height,
                            value: None,
                            selected: Some(selected == Some((track.id, clip.id))),
                        });
                    }
                }
                items
            }
            "eq_dock" => {
                use crate::ameui::shell::draw_eq::{
                    eq_dock_parameters, EqDockGeometry, EqDockTarget,
                };
                use hirari_core_bridge::parametric_eq as eq_params;
                let track_id = self
                    .selected_clip
                    .get()
                    .map(|(track_id, _)| track_id)
                    .unwrap_or_else(|| self.piano_track.get());
                let tracks = self.tracks.get();
                let Some((_, parameters)) =
                    eq_dock_parameters(self.core.as_ref(), &tracks, track_id)
                else {
                    return Vec::new();
                };
                let Some((_, _, width, height)) = self.eq_dock_bounds else {
                    return Vec::new();
                };
                let _ = (width, height);
                let geometry = EqDockGeometry::local(f64::from(width), f64::from(height));
                let describe = |frequency: f32, gain: f32| {
                    format!(
                        "{} Hz {:+.1} dB",
                        if frequency >= 1_000.0 {
                            format!("{:.1}k", frequency / 1_000.0)
                        } else {
                            format!("{frequency:.0}")
                        },
                        gain
                    )
                };
                let dragged = self.eq_dock_drag.map(|drag| drag.target);
                let mut items = Vec::new();
                for (band, (x, y)) in geometry.band_nodes(&parameters).iter().enumerate() {
                    let base = 2 + band * 4;
                    let frequency =
                        eq_params::from_normalized_parameter(base + 1, parameters[base + 1])
                            .unwrap_or(100.0);
                    let gain = eq_params::from_normalized_parameter(base + 2, parameters[base + 2])
                        .unwrap_or(0.0);
                    items.push(CanvasAccessibilityItem {
                        tooltip: None,
                        action: None,
                        label: format!("EQ band {} {}", band + 1, describe(frequency, gain)),
                        role: CanvasItemRole::Button,
                        x: *x as f32 - 9.0,
                        y: *y as f32 - 9.0,
                        width: 18.0,
                        height: 18.0,
                        value: None,
                        selected: Some(dragged == Some(EqDockTarget::Band(band as u8))),
                    });
                }
                for (target, enabled_id, freq_id, label) in [
                    (
                        EqDockTarget::HighPass,
                        eq_params::ID_HPF_ENABLED,
                        eq_params::ID_HPF_FREQ,
                        "EQ high-pass handle",
                    ),
                    (
                        EqDockTarget::LowPass,
                        eq_params::ID_LPF_ENABLED,
                        eq_params::ID_LPF_FREQ,
                        "EQ low-pass handle",
                    ),
                ] {
                    let enabled = parameters[enabled_id] >= 0.5;
                    let frequency =
                        eq_params::from_normalized_parameter(freq_id, parameters[freq_id])
                            .unwrap_or(1_000.0);
                    let x = geometry.x_at_freq(frequency);
                    let y = geometry.y_at_gain(if enabled { -3.0 } else { 0.0 });
                    items.push(CanvasAccessibilityItem {
                        tooltip: None,
                        action: None,
                        label: format!(
                            "{label} {}{}",
                            describe(frequency, 0.0),
                            if enabled { "" } else { " (inactive)" }
                        ),
                        role: CanvasItemRole::Button,
                        x: x as f32 - 9.0,
                        y: y as f32 - 9.0,
                        width: 18.0,
                        height: 18.0,
                        value: None,
                        selected: Some(dragged == Some(target)),
                    });
                }
                items.truncate(MAX_ITEMS);
                items
            }
            "piano" => {
                let geometry = self.piano_geometry;
                let track_id = self.piano_track.get();
                let selected = self.selected_note.get();
                let notes = self.piano_notes.get();
                let visible_notes: Vec<PianoNote> = notes
                    .iter()
                    .filter(|note| note.track_id == track_id)
                    .cloned()
                    .collect();
                let mut items: Vec<CanvasAccessibilityItem> = visible_notes
                    .iter()
                    .take(MAX_ITEMS)
                    .map(|note| CanvasAccessibilityItem {
                        tooltip: None,
                        action: None,
                        label: format!(
                            "Note {} velocity {}",
                            midi_pitch_label(note.pitch),
                            note.velocity
                        ),
                        role: CanvasItemRole::Button,
                        x: geometry.x_for_beat(note.start_beat),
                        y: geometry.y_for_pitch(note.pitch),
                        width: (note.length_beats * geometry.px_per_beat).max(2.0),
                        height: geometry.px_per_pitch.max(1.0),
                        value: None,
                        selected: Some(
                            notes
                                .iter()
                                .position(|probe| {
                                    probe.track_id == track_id
                                        && probe.start_beat == note.start_beat
                                        && probe.pitch == note.pitch
                                })
                                .map(|index| selected == Some(index))
                                .unwrap_or(false),
                        ),
                    })
                    .collect();
                // The velocity lane participates too: one controller bar per
                // note with its velocity exposed as the label.
                if self.piano_canvas_height > 0.0 {
                    for note in &visible_notes {
                        let x = f64::from(velocity_bar_x(&geometry, note));
                        if x < 0.0 {
                            continue;
                        }
                        let bar_top = lane_y_for_velocity(self.piano_canvas_height, note.velocity);
                        let bar_height = self.piano_canvas_height - bar_top;
                        items.push(CanvasAccessibilityItem {
                            tooltip: None,
                            action: None,
                            label: format!("Velocity bar {}", note.velocity),
                            role: CanvasItemRole::Button,
                            x: x as f32,
                            y: bar_top,
                            width: 4.0,
                            height: bar_height,
                            value: None,
                            selected: None,
                        });
                    }
                }
                items
            }
            _ => Vec::new(),
        }
    }


    /// Non-destructive scene revision (#111): the renderer compares the
    /// returned value against the last drawn revision, so this `&self`
    /// query must never consume snapshot state. The seen-snapshot
    /// comparison that used to live here now runs at poll time
    /// (`refresh_canvas_scene_revisions`) and bumps the arrange/piano
    /// revision cells. Waveform/spectrum ride the shared plot-frame
    /// revision; notation draws only the piano track, its measures
    /// and its notes (no playhead), so it shares the piano revision —
    /// folded with the notation window state (see
    /// `notation_scene_revision`) so a header scroll/zoom repaints
    /// even while paused, when no snapshot diff would bump it. The
    /// piano canvas folds its own window state the same way (see
    /// `piano_scene_revision` in `draw_piano.rs`) so its header
    /// scroll/zoom/follow presses repaint while paused too.
    /// During a project transition
    /// there is no settled revision (`None` → the dirty fallback).
    fn __app_canvas_scene_revision(&self, canvas_id: &str) -> Option<u64> {
        if self.project_transition_active() {
            return None;
        }
        match canvas_id {
            "waveform" | "spectrum" => Some(self.plots.snapshot().revision),
            "arrange" => Some(self.arrange_scene_revision.get()),
            "piano" => Some(crate::ameui::shell::draw_piano::piano_scene_revision(
                self.piano_scene_revision.get(),
            )),
            "notation" => Some(crate::ameui::shell::draw_notation::notation_scene_revision(
                self.piano_scene_revision.get(),
            )),
            _ => None,
        }
    }


    /// Fallback dirty query for canvases without a scene revision. The
    /// renderer only consults this when `canvas_scene_revision` returns
    /// `None` (its `Some` arm compares revisions instead), so canvases
    /// with a revision report clean here and revision-less canvases
    /// stay always-dirty, as before.
    fn __app_canvas_scene_dirty(&self, canvas_id: &str) -> bool {
        if self.project_transition_active() {
            return true;
        }
        self.canvas_scene_revision(canvas_id).is_none()
    }
}
