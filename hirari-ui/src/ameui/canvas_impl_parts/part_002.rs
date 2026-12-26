

impl HirariAmeApp {

    /// True while any gesture-scoped arrange-canvas state is armed:
    /// ruler pan/seek (`panning`/`seeking`, including every clip-drag
    /// sub-state hung off `seeking`), the Shift marquee, automation
    /// and arranger-lane drags, the warp/hitpoint working set, and
    /// the thread-local comp-lane swipe and marker-chip drag.
    /// Instantaneous Downs (tool clicks, header toggles) arm none of
    /// these. Used to expire a stale gesture-owner claim (round-28
    /// P3-5) once the gesture it guarded is gone.
    fn arrange_gesture_active(&self) -> bool {
        self.seeking
            || self.panning
            || self.arrange_marquee.is_some()
            || self.auto_edit.is_some()
            || self.arranger_lane_drag.is_some()
            || self.marker_chip_drag().is_some()
            || self.comp_lane_drag().is_some()
            || self.warp_working.is_some()
            || self.move_clip.is_some()
            || self.trim_clip.is_some()
            || self.slip_clip.is_some()
            || self.clip_fade_drag.is_some()
            || self.clip_gain_drag.is_some()
    }

    pub(in crate::ameui) fn canvas_pointer_event_impl(
        &mut self,
        canvas_id: &str,
        event: CanvasPointerEvent,
    ) -> bool {
        if canvas_id == "arrange_overview" {
            return self.on_arrange_overview_pointer(event);
        }
        if canvas_id == "eq_dock" {
            return self.on_eq_dock_pointer(event);
        }
        if canvas_id == "tempo_graph" {
            return self.on_tempo_graph_pointer(event);
        }
        if canvas_id == "mixer_dock" {
            return self.on_mixer_pointer(event);
        }

            if canvas_id == "piano" {
                // The piano handler never inspects the button, so a
                // secondary press would otherwise add/move notes. Reject
                // it here (the framework then queries the canvas
                // context menu, which is empty for the piano roll).
                if event.button == Some(ame_ui::event::PointerButton::Secondary) {
                    return false;
                }
                return self.on_piano_pointer(event);
            }
            if canvas_id == "notation" {
                // Score editing (round-13 F6, bounded v1) rides the
                // piano roll's own gesture state and committer (see
                // `on_notation_pointer` in draw_notation.rs; no new
                // gesture-state type lives here). Secondary presses
                // never engage it, like the piano roll above.
                if event.button == Some(ame_ui::event::PointerButton::Secondary) {
                    return false;
                }
                return self.on_notation_pointer(event);
            }
            if canvas_id != "arrange" {
                return false;
            }
            // Right-clicks are not arrange gestures: no tool branch
            // below handles Secondary (the overview guard likewise
            // accepts only None|Primary), so reject here at the
            // arrange entry instead of letting a secondary press
            // fall into the warp/hitpoint or seek arms.
            if event.button == Some(ame_ui::event::PointerButton::Secondary) {
                return false;
            }
            // Hover highlight: track header / clip under the idle pointer,
            // cleared on Leave. Return true only when the hover changed so
            // the window repaints without stealing active drag gestures.
            let mut hover_changed = false;
            if matches!(
                event.phase,
                CanvasPointerPhase::Enter | CanvasPointerPhase::Moved | CanvasPointerPhase::Leave
            ) && !self.seeking
                && self.arrange_active_pointer_id.is_none()
                && event.button.is_none()
            {
                let (next_track, next_clip, next_marker, next_auto, next_handle, next_section) =
                    if event.phase == CanvasPointerPhase::Leave {
                        (
                            0u32,
                            (0u32, 0i32),
                            0u32,
                            (0u32, 0u32),
                            (0u32, 0i32, 0u8),
                            0u32,
                        )
                    } else {
                        let geometry = self.arrange_geometry;
                        let marker_hover = if (event.y as f32) < geometry.ruler_height - 14.0
                            && (event.x as f32) >= geometry.header_width
                        {
                            let beat = geometry.beat_for_x(event.x as f32);
                            let mut chip_markers = self.markers.get();
                            chip_markers.sort_by(|a, b| {
                                a.beat
                                    .partial_cmp(&b.beat)
                                    .unwrap_or(std::cmp::Ordering::Equal)
                            });
                            let timeline_end = f64::from(self.timeline_end_beats.get());
                            chip_markers
                                .iter()
                                .enumerate()
                                .find_map(|(index, marker)| {
                                    if marker.beat < 0.0 {
                                        return None;
                                    }
                                    let end = marker.end_beat.unwrap_or_else(|| {
                                        chip_markers
                                            .get(index + 1)
                                            .map(|next| next.beat)
                                            .unwrap_or(timeline_end)
                                    });
                                    (f64::from(beat) >= marker.beat && f64::from(beat) < end)
                                        .then_some(marker.id)
                                })
                                .unwrap_or(0)
                        } else {
                            0
                        };
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let auto_hover = if self.auto_mode.get()
                            && geometry.lane_height > 0.0
                            && (event.y as f32) >= geometry.ruler_height
                            && (event.x as f32) >= geometry.header_width
                        {
                            let lane_index = ((event.y as f32 - geometry.ruler_height)
                                / geometry.lane_height)
                                as usize;
                            tracks.get(lane_index).map_or((0u32, 0u32), |track| {
                                let lane = self.auto_lane.get();
                                let empty = Vec::new();
                                let points = match lane {
                                    0 => &track.volume_automation,
                                    1 => &track.pan_automation,
                                    lane_index => track
                                        .plugin_automation
                                        .get((lane_index - 2) as usize)
                                        .map(|lane| &lane.points)
                                        .unwrap_or(&empty),
                                };
                                let lane_top = geometry.ruler_height
                                    + lane_index as f32 * geometry.lane_height;
                                let inner = (geometry.lane_height - 8.0).max(4.0);
                                let (min_value, max_value) = match lane {
                                    0 => (0.0_f32, 2.0_f32),
                                    1 => (-1.0_f32, 1.0_f32),
                                    _ => (0.0_f32, 1.0_f32),
                                };
                                let span = (max_value - min_value).max(f32::EPSILON);
                                points
                                    .iter()
                                    .enumerate()
                                    .find(|(_, point)| {
                                        let x = f64::from(geometry.x_for_beat(point.beat));
                                        let y = f64::from(
                                            lane_top
                                                + 4.0
                                                + inner * (1.0 - (point.value - min_value) / span),
                                        );
                                        (x - event.x).abs() <= 7.0 && (y - event.y).abs() <= 6.0
                                    })
                                    .map(|(index, _)| (track.id, index as u32 + 1))
                                    .unwrap_or((0u32, 0u32))
                            })
                        } else {
                            (0u32, 0u32)
                        };
                        let section_hover = if (event.y as f32) >= geometry.ruler_height - 6.0
                            && (event.y as f32) < geometry.ruler_height
                            && (event.x as f32) >= geometry.header_width
                        {
                            let beat = geometry.beat_for_x(event.x as f32);
                            self.arranger_sections
                                .get()
                                .into_iter()
                                .find(|section| {
                                    f64::from(beat) >= f64::from(section.start_beat)
                                        && f64::from(beat) < f64::from(section.end_beat)
                                })
                                .map(|section| section.id)
                                .unwrap_or(0)
                        } else {
                            0
                        };
                        let lane = if geometry.lane_height > 0.0
                            && (event.y as f32) >= geometry.ruler_height
                        {
                            Some(
                                ((event.y as f32 - geometry.ruler_height) / geometry.lane_height)
                                    .floor() as usize,
                            )
                        } else {
                            None
                        };
                        if (event.y as f32) >= geometry.ruler_height
                            && (event.x as f32) < geometry.header_width
                        {
                            (
                                lane.and_then(|index| tracks.get(index))
                                    .map(|track| track.id)
                                    .unwrap_or(0),
                                (0u32, 0i32),
                                marker_hover,
                                auto_hover,
                                (0u32, 0i32, 0u8),
                                section_hover,
                            )
                        } else if let Some((track_id, clip_id)) =
                            clip_at(&tracks, &geometry, event.x as f32, event.y as f32)
                        {
                            let handle = if !self.auto_mode.get() && !self.arrange_locked.get() {
                                let selected_primary = self.selected_clip.get();
                                let selected_extra = self.selected_clips.get();
                                let track = tracks.iter().find(|track| track.id == track_id);
                                let clip = track.and_then(|track| {
                                    track.clips.iter().find(|clip| clip.id == clip_id)
                                });
                                let selected = selected_primary == Some((track_id, clip_id))
                                    || selected_extra.contains(&(track_id, clip_id))
                                    || (selected_primary.is_none()
                                        && selected_extra.is_empty()
                                        && self.auto_track.get() == track_id);
                                match (track, clip) {
                                    (Some(track), Some(clip))
                                        if selected
                                            && matches!(track.kind.as_str(), "Audio" | "Vocal") =>
                                    {
                                        let lane_index = ((event.y as f32 - geometry.ruler_height)
                                            / geometry.lane_height)
                                            .floor()
                                            .max(0.0)
                                            as usize;
                                        let (lane_top, lane_height) = geometry.clip_lane(
                                            lane_index,
                                            track.has_mixed_clips(),
                                            clip.midi,
                                        );
                                        if let Some(edge) = clip_fade_handle_at(
                                            &geometry,
                                            lane_top,
                                            lane_height,
                                            clip,
                                            event.x as f32,
                                            event.y as f32,
                                        ) {
                                            (
                                                track_id,
                                                clip_id,
                                                match edge {
                                                    ClipFadeEdge::In => 1u8,
                                                    ClipFadeEdge::Out => 2u8,
                                                },
                                            )
                                        } else if clip_gain_handle_at(
                                            &geometry,
                                            lane_top,
                                            lane_height,
                                            clip,
                                            event.x as f32,
                                            event.y as f32,
                                        ) {
                                            (track_id, clip_id, 3u8)
                                        } else {
                                            (0u32, 0i32, 0u8)
                                        }
                                    }
                                    _ => (0u32, 0i32, 0u8),
                                }
                            } else {
                                (0u32, 0i32, 0u8)
                            };
                            (
                                0u32,
                                (track_id, clip_id),
                                0u32,
                                (0u32, 0u32),
                                handle,
                                section_hover,
                            )
                        } else {
                            (
                                0u32,
                                (0u32, 0i32),
                                marker_hover,
                                auto_hover,
                                (0u32, 0i32, 0u8),
                                section_hover,
                            )
                        }
                    };
                if next_track != self.arrange_hover_track.get() {
                    self.arrange_hover_track.set(next_track);
                    hover_changed = true;
                }
                if next_clip != self.arrange_hover_clip.get() {
                    self.arrange_hover_clip.set(next_clip);
                    hover_changed = true;
                }
                if next_marker != self.arrange_hover_marker.get() {
                    self.arrange_hover_marker.set(next_marker);
                    hover_changed = true;
                }
                if next_auto != self.arrange_hover_auto.get() {
                    self.arrange_hover_auto.set(next_auto);
                    hover_changed = true;
                }
                if next_handle != self.arrange_hover_handle.get() {
                    self.arrange_hover_handle.set(next_handle);
                    hover_changed = true;
                }
                if next_section != self.arrange_hover_section.get() {
                    self.arrange_hover_section.set(next_section);
                    hover_changed = true;
                }
            }
            if matches!(
                event.phase,
                CanvasPointerPhase::Enter | CanvasPointerPhase::Leave
            ) {
                return hover_changed;
            }
            // Gesture ownership (round-28 P3-5): the first Down claims
            // the gesture for its `pointer_id`; while that claim stands
            // and a gesture is still armed, events from any other
            // tracked pointer are ignored wholesale — a second touch
            // Down must not overwrite `down_x`/`pan_last_x` or reset
            // `panning_crossed`, its Up must not seek/release the
            // owner's pan, and its chip Down must not arm a cycle
            // under a live pan. `pointer_id: None` (mouse) always
            // passes as the legacy single-pointer owner. A claim whose
            // gesture is no longer armed (instantaneous tool click,
            // shift-click toggle, Escape-cancel in the view layer)
            // expires here so it can never wedge a later pointer.
            if self.arrange_active_pointer_id.is_some() && !self.arrange_gesture_active() {
                self.arrange_active_pointer_id = None;
            }
            if let Some(active) = self.arrange_active_pointer_id {
                if matches!(event.pointer_id, Some(id) if active != Some(id)) {
                    return false;
                }
            }
            match event.phase {
                CanvasPointerPhase::Enter | CanvasPointerPhase::Leave => hover_changed,
                CanvasPointerPhase::Down => self.arrange_pointer_down(event),
                CanvasPointerPhase::Moved => {
                    if self.auto_edit.is_some() {
                        let readout = {
                            let Some(edit) = self.auto_edit.as_mut() else {
                                return true;
                            };
                            let px_per_beat = self.arrange_geometry.px_per_beat;
                            let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                            let raw_beats = if px_per_beat > 0.0 {
                                ((event.x - edit.down_x) / f64::from(px_per_beat)) as f32
                            } else {
                                0.0
                            };
                            edit.delta_beats = (raw_beats / step).round() * step;
                            // Value delta from vertical travel, sign follows the
                            // drawn mapping (up raises the value). Both lanes
                            // span 2 value units, so the scale is uniform.
                            let inner = (self.arrange_geometry.lane_height - 8.0).max(4.0);
                            if inner > 0.0 {
                                edit.delta_value = ((edit.down_y - event.y) as f32 / inner) * 2.0;
                            }
                            Self::auto_edit_readout(edit)
                        };
                        // Live readout of the grabbed point, updated on
                        // every Moved (single or group), not only on
                        // release — the tempo graph's status idiom.
                        self.status.set(readout);
                        return true;
                    }
                    if self.arranger_lane_drag.is_some() {
                        // The live segment follows the pointer on the snap
                        // grid: move keeps the length, the edges resize.
                        let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                        let snapped = (f64::from(beat) / f64::from(step)).round() * f64::from(step);
                        if let Some(drag) = self.arranger_lane_drag.as_mut() {
                            match drag.edge {
                                1 => {
                                    drag.start_beat = (snapped as f32).min(drag.end_beat - step);
                                }
                                2 => {
                                    drag.end_beat = (snapped as f32).max(drag.start_beat + step);
                                }
                                _ => {
                                    let length = drag.end_beat - drag.start_beat;
                                    let anchor = (snapped - f64::from(drag.grab_offset)) as f32;
                                    drag.start_beat = anchor.max(0.0);
                                    drag.end_beat = drag.start_beat + length;
                                }
                            }
                        }
                        return true;
                    }
                    if let Some(marquee) = &mut self.arrange_marquee {
                        marquee.2 = event.x;
                        marquee.3 = event.y;
                        return true;
                    }
                    if self.comp_lane_drag().is_some() {
                        // Escape cancels through the sibling path in the
                        // view layer, which clears `seeking` (the comp drag
                        // rides `LaneDrag::Hold` under it); a cleared flag
                        // discards the gesture here with no core write.
                        if !self.seeking {
                            self.clear_comp_lane_drag();
                            return true;
                        }
                        let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                        self.update_comp_lane_drag(beat);
                        return true;
                    }
                    if self.marker_chip_drag().is_some() {
                        self.update_marker_chip_drag(&event);
                        return true;
                    }
                    if self.panning {
                        // A ruler press still within the click threshold
                        // has not panned yet: it may release as a seek
                        // (see the Up arm). The crossing move pans the
                        // FULL travel from the press point (no lag from
                        // sub-threshold moves) and latches `panning_crossed`
                        // so a drag back inside the threshold can never
                        // release as a seek (round-25 P2-3/D6).
                        let px_per_beat = self.arrange_geometry.px_per_beat;
                        if px_per_beat > 0.0 && self.click_distance(&event) > 4.0 {
                            let from_x = if self.panning_crossed {
                                self.pan_last_x
                            } else {
                                self.down_x
                            };
                            self.panning_crossed = true;
                            let delta_beats = ((event.x - from_x) / f64::from(px_per_beat)) as f32;
                            self.arrange_scroll_beats
                                .set((self.arrange_scroll_beats.get() - delta_beats).max(0.0));
                        }
                        self.pan_last_x = event.x;
                        true
                    } else if self.warp_working.is_some() {
                        // Same drag slot, two modes: warp markers
                        // (clip carries any) vs hitpoints (warp-tool
                        // fallback, see `warp_down` precedence).
                        if self
                            .warp_working
                            .as_ref()
                            .is_some_and(|drag| drag.hitpoint_mode)
                        {
                            self.hitpoint_move(event.x);
                        } else {
                            self.warp_move(event.x);
                        }
                        true
                    } else if self.seeking {
                        match self.down_mode {
                            LaneDrag::Hold => true,
                            LaneDrag::TrimLeft | LaneDrag::TrimRight => {
                                if self.click_distance(&event) <= 4.0 {
                                    true
                                } else {
                                    let px_per_beat = self.arrange_geometry.px_per_beat;
                                    if px_per_beat > 0.0 {
                                        let raw = ((event.x - self.down_x) / f64::from(px_per_beat))
                                            as f32;
                                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                                        let snapped = (raw / step).round() * step;
                                        // Clamp the preview delta through the
                                        // same fraction math the commit uses.
                                        self.trim_delta_beats = self.clamped_trim_delta(snapped);
                                        self.status.set(format!(
                                            "TRIM {} · {:+.2} BEATS",
                                            match self.trim_edge {
                                                TrimEdge::Left => "LEFT",
                                                TrimEdge::Right => "RIGHT",
                                            },
                                            self.trim_delta_beats
                                        ));
                                    }
                                    true
                                }
                            }
                            LaneDrag::Move => {
                                self.update_clip_move_preview(&event);
                                true
                            }
                            LaneDrag::Slip => {
                                if self.click_distance(&event) <= 4.0 {
                                    true
                                } else {
                                    let px_per_beat = self.arrange_geometry.px_per_beat;
                                    if px_per_beat > 0.0 {
                                        let raw = ((event.x - self.slip_down_x)
                                            / f64::from(px_per_beat))
                                            as f32;
                                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                                        let snapped = (raw / step).round() * step;
                                        // Clamp the slip to the media bounds the
                                        // engine enforces: the trim window must
                                        // stay inside the base media.
                                        self.slip_delta_beats = self.clamped_slip_delta(snapped);
                                        self.status.set(format!(
                                            "SLIP {:+.2} BEATS",
                                            self.slip_delta_beats
                                        ));
                                    }
                                    true
                                }
                            }
                            LaneDrag::FadeDrag | LaneDrag::GainDrag => {
                                self.update_clip_level_preview(&event);
                                true
                            }
                            LaneDrag::Seek => {
                                if self.click_distance(&event) <= 4.0 {
                                    // Still a click candidate; seek on release.
                                    true
                                } else {
                                    self.seek_arrange(event.x)
                                }
                            }
                        }
                    } else {
                        hover_changed
                    }
                }
                CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled => {
                    // Owner release (round-28 P3-5): clear the claim
                    // before dispatch so the early returns below
                    // (marquee / auto-edit) cannot leak it. Intruder
                    // releases never reach here (gated above).
                    self.arrange_active_pointer_id = None;
                    // Comp-lane swipe commit: exactly one core swipe on a
                    // live release; a Cancelled press (or an Escape that
                    // cleared `seeking`) discards with no core write. The
                    // shared cleanup below still runs (the drag rides
                    // `LaneDrag::Hold`, so its match arm stays a no-op).
                    if let Some(drag) = self.take_comp_lane_drag() {
                        if event.phase == CanvasPointerPhase::Up && self.seeking {
                            self.commit_comp_lane_drag(drag, &event);
                        }
                    }
                    // Marker-chip release: a tap arms the cycle section,
                    // a crossed drag retimes in one marker-history step.
                    // A Cancelled press discards the preview-only drag
                    // with no core write and no cycle arm.
                    if let Some(drag) = self.take_marker_chip_drag() {
                        if event.phase == CanvasPointerPhase::Up {
                            self.commit_marker_chip_drag(drag, &event);
                        }
                        return true;
                    }
                    if event.phase == CanvasPointerPhase::Up && self.panning {
                        // Ruler click (the press never crossed the pan
                        // threshold): seek to the pressed beat like a
                        // lane click, without disturbing the clip
                        // selection (the TimelineView scrub precedent).
                        // A press in the header indent pans only — it
                        // has no beat. Seek is transport state, not an
                        // undoable edit, exactly like `seek_arrange`'s
                        // lane callers.
                        if !self.panning_crossed
                            && self.click_distance(&event) <= 4.0
                            && self.down_x >= f64::from(self.arrange_geometry.header_width)
                        {
                            self.seek_arrange(self.down_x);
                        }
                    }
                    if let Some((x1, y1, x2, y2)) = self.arrange_marquee.take() {
                        if event.phase == CanvasPointerPhase::Up {
                            if self.auto_mode.get() {
                                // A Shift-marquee started in AUTO mode
                                // selects automation points, never clips.
                                self.select_auto_points_in_marquee(x1, y1, x2, y2);
                                self.seeking = false;
                                self.down_clip = None;
                                return true;
                            }
                            let (min_x, max_x) = (x1.min(x2), x1.max(x2));
                            let (min_y, max_y) = (y1.min(y2), y1.max(y2));
                            let tracks = visible_arrange_tracks(self.tracks.get());
                            let mut hits: Vec<(u32, i32)> = Vec::new();
                            for (lane, track) in tracks.iter().enumerate() {
                                let mixed = track.has_mixed_clips();
                                for clip in &track.clips {
                                    let (lane_top, lane_height) =
                                        self.arrange_geometry.clip_lane(lane, mixed, clip.midi);
                                    let clip_x1 = f64::from(
                                        self.arrange_geometry.x_for_beat(clip.start_beat),
                                    );
                                    let clip_x2 = f64::from(
                                        self.arrange_geometry
                                            .x_for_beat(clip.start_beat + clip.length_beats),
                                    );
                                    let clip_y1 = f64::from(lane_top);
                                    let clip_y2 = clip_y1 + f64::from(lane_height);
                                    if clip_x1 < max_x
                                        && clip_x2 > min_x
                                        && clip_y1 < max_y
                                        && clip_y2 > min_y
                                    {
                                        hits.push((track.id, clip.id));
                                    }
                                }
                            }
                            // Shift marquees add to the existing selection.
                            let mut effective = self.selected_clips.get();
                            if let Some(primary) = self.selected_clip.get() {
                                if !effective.contains(&primary) {
                                    effective.push(primary);
                                }
                            }
                            effective.extend(hits.iter().copied());
                            let mut ordered: Vec<(u32, i32)> = Vec::new();
                            for track in &tracks {
                                for clip in &track.clips {
                                    let candidate = (track.id, clip.id);
                                    if effective.contains(&candidate)
                                        && !ordered.contains(&candidate)
                                    {
                                        ordered.push(candidate);
                                    }
                                }
                            }
                            if let Some((first_track, first_clip)) = hits.first().copied() {
                                self.selected_clip.set(Some((first_track, first_clip)));
                                let first = tracks
                                    .iter()
                                    .find(|track| track.id == first_track)
                                    .and_then(|track| {
                                        track.clips.iter().find(|clip| clip.id == first_clip)
                                    });
                                self.selected_midi_onsets
                                    .set(first.and_then(|clip| clip.midi_onsets));
                                if first.is_some_and(|clip| clip.midi) {
                                    self.piano_track.set(first_track);
                                }
                            }
                            let count = ordered.len();
                            self.selected_clips.set(ordered);
                            self.status.set(format!("{count} CLIPS SELECTED"));
                        }
                        self.seeking = false;
                        self.down_clip = None;
                        return true;
                    }
                    if self.auto_edit.is_some() {
                        if event.phase == CanvasPointerPhase::Up {
                            self.commit_auto_edit();
                        } else {
                            self.auto_edit = None;
                        }
                        return true;
                    }
                    if event.phase == CanvasPointerPhase::Up {
                        self.update_clip_level_preview(&event);
                        match self.down_mode {
                            LaneDrag::Move if self.seeking => {
                                self.update_clip_move_preview(&event);
                                self.commit_clip_move();
                            }
                            LaneDrag::Move => {}
                            LaneDrag::TrimLeft | LaneDrag::TrimRight => self.commit_clip_trim(),
                            LaneDrag::Slip => self.commit_clip_slip(),
                            LaneDrag::FadeDrag => self.commit_clip_fades(),
                            LaneDrag::GainDrag => self.commit_clip_gain(),
                            LaneDrag::Hold => {}
                            LaneDrag::Seek => {
                                if self.seeking && self.click_distance(&event) <= 4.0 {
                                    // Click on empty lane space seeks on release.
                                    self.selected_clip.set(None);
                                    self.selected_clips.set(Vec::new());
                                    self.seek_arrange(self.down_x);
                                }
                            }
                        }
                    }
                    self.clear_clip_level_preview();
                    if self
                        .warp_working
                        .as_ref()
                        .is_some_and(|drag| drag.hitpoint_mode)
                    {
                        // Hitpoint drags commit once on release
                        // (bulk set); a cancelled press discards
                        // the working set with no core write.
                        if event.phase == CanvasPointerPhase::Up {
                            self.hitpoint_up();
                        } else {
                            self.hitpoint_cancel();
                        }
                    } else if self.warp_working.take().is_some() {
                        self.warp_up();
                    }
                    if let Some(drag) = self.arranger_lane_drag.take() {
                        self.commit_arranger_lane_drag(drag);
                    }
                    self.seeking = false;
                    self.panning = false;
                    self.down_clip = None;
                    if self.move_clip.is_some() {
                        self.dirty_layout
                            .set(self.dirty_layout.get().wrapping_add(1));
                    }
                    self.move_clip = None;
                    self.move_copy = false;
                    self.move_midi_onsets = None;
                    self.move_destination = None;
                    self.move_audio_across_tracks = false;
                    self.move_delta_beats = 0.0;
                    self.trim_clip = None;
                    self.trim_delta_beats = 0.0;
                    self.slip_clip = None;
                    self.slip_delta_beats = 0.0;
                    true
                }
            }
        
    }
}
