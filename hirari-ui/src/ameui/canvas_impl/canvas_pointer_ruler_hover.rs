(|| {

                    if (event.y as f32) < self.arrange_geometry.ruler_height {
                        // The section chips sit in the ruler band. A tap
                        // on one keeps the landed behavior (the release
                        // arms the cycle brace to that section so the SEC
                        // tools and loop transport act on it); crossing
                        // the 4px click threshold turns the press into a
                        // chip drag that retimes (interior) or resizes
                        // (explicit edges of a ranged marker) on release.
                        // A press between chips still pans (slice 4). The
                        // hit spans mirror the drawn chips: an explicit
                        // end when ranged, otherwise to the next marker.
                        let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                        let mut chip_markers = self.markers.get();
                        chip_markers.sort_by(|a, b| {
                            a.beat
                                .partial_cmp(&b.beat)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        });
                        let timeline_end = f64::from(self.timeline_end_beats.get());
                        let chip_hit =
                            chip_markers.iter().enumerate().find_map(|(index, marker)| {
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
                                    .then(|| (marker.clone(), end))
                            });
                        if let Some((marker, effective_end)) = chip_hit {
                            let edge_beats =
                                3.0 / f64::from(self.arrange_geometry.px_per_beat.max(1.0));
                            let press = f64::from(beat);
                            let edge =
                                if marker.end_beat.is_some() && press - marker.beat <= edge_beats {
                                    1u8
                                } else if marker.end_beat.is_some()
                                    && effective_end - press <= edge_beats
                                {
                                    2u8
                                } else {
                                    0u8
                                };
                            self.set_marker_chip_drag(MarkerChipDrag {
                                id: marker.id,
                                label: marker.label.clone(),
                                orig_beat: marker.beat,
                                orig_end_beat: marker.end_beat,
                                orig_effective_end: effective_end,
                                edge,
                                grab_offset: press - marker.beat,
                                down_x: event.x,
                                down_y: event.y,
                                crossed: false,
                                current_beat: marker.beat,
                                current_end_beat: marker.end_beat,
                            });
                            return true;
                        }
                        // Ruler click seeks; ruler drag pans (slice 4).
                        // The cycle brace is edited on the TimelineView
                        // ruler. Record the press point so the release
                        // can tell a click (seek to the pressed beat,
                        // the lane-Seek precedent) from a pan drag; the
                        // pan itself is deferred until the click
                        // threshold is crossed (see the Moved arm).
                        self.panning = true;
                        self.panning_crossed = false;
                        self.pan_last_x = event.x;
                        self.down_x = event.x;
                        self.down_y = event.y;
                        true
                    } else if (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                        && self.auto_mode.get()
                    {
                        // Automation mode: press near a point to move it,
                        // elsewhere on the lane to add one (parity).
                        if event.modifiers.shift {
                            // Shift-drag marquees automation points
                            // (selection only, so it works under the
                            // arrange lock like the piano marquee). The
                            // shared arrange marquee slot drives the
                            // live rect paint and the poll repaint dim;
                            // the release routes here by `auto_mode`.
                            self.arrange_marquee = Some((event.x, event.y, event.x, event.y));
                            return true;
                        }
                        if self.arrange_locked.get() {
                            return true;
                        }
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let lane_index = ((event.y as f32 - self.arrange_geometry.ruler_height)
                            / self.arrange_geometry.lane_height)
                            as usize;
                        let lane = self.auto_lane.get();
                        let mut found: Option<AutoEdit> = None;
                        if let Some(track) = tracks.get(lane_index) {
                            // Lanes 2+ are the track's persisted
                            // plugin-parameter lanes, edited in a 0..1
                            // normalized window like the mixer page.
                            let empty_points: Vec<
                                crate::ui_shared::arrange_model::AutomationPoint,
                            > = Vec::new();
                            let points: &[crate::ui_shared::arrange_model::AutomationPoint] =
                                match lane {
                                    0 => &track.volume_automation,
                                    1 => &track.pan_automation,
                                    lane_index => track
                                        .plugin_automation
                                        .get((lane_index - 2) as usize)
                                        .map(|lane| lane.points.as_slice())
                                        .unwrap_or(&empty_points),
                                };
                            let local_y = event.y as f32;
                            let lane_top = self.arrange_geometry.ruler_height
                                + lane_index as f32 * self.arrange_geometry.lane_height;
                            let inner = (self.arrange_geometry.lane_height - 8.0).max(4.0);
                            let (min_value, max_value) = match lane {
                                0 => (0.0_f32, 2.0_f32),
                                1 => (-1.0_f32, 1.0_f32),
                                _ => (0.0_f32, 1.0_f32),
                            };
                            let span = max_value - min_value;
                            let nearest = points.iter().enumerate().min_by(|(_, a), (_, b)| {
                                let da = ((a.beat
                                    - self.arrange_geometry.beat_for_x(event.x as f32))
                                    * self.arrange_geometry.px_per_beat)
                                    .abs();
                                let db = ((b.beat
                                    - self.arrange_geometry.beat_for_x(event.x as f32))
                                    * self.arrange_geometry.px_per_beat)
                                    .abs();
                                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                            });
                            if let Some((point_index, point)) = nearest {
                                let py = lane_top
                                    + 4.0
                                    + inner * (1.0 - (point.value - min_value) / span);
                                if (py - local_y).abs() <= 6.0 {
                                    // A press on a point inside a
                                    // multi-selection drags the whole
                                    // group; any other plain press resets
                                    // to single-point (piano precedent).
                                    let effective = if self.auto_track.get() == track.id {
                                        effective_auto_points(
                                            self.auto_point.get(),
                                            &self.auto_points.get(),
                                        )
                                    } else {
                                        Vec::new()
                                    };
                                    let group_drag =
                                        effective.len() > 1 && effective.contains(&point_index);
                                    let others = if group_drag {
                                        effective
                                            .iter()
                                            .copied()
                                            .filter(|index| *index != point_index)
                                            .filter_map(|index| {
                                                points
                                                    .get(index)
                                                    .map(|other| (index, other.beat, other.value))
                                            })
                                            .collect()
                                    } else {
                                        Vec::new()
                                    };
                                    if group_drag {
                                        self.auto_points.set(
                                            effective
                                                .iter()
                                                .copied()
                                                .filter(|index| *index != point_index)
                                                .collect(),
                                        );
                                    } else {
                                        self.auto_points.set(Vec::new());
                                    }
                                    found = Some(AutoEdit {
                                        track_id: track.id,
                                        lane,
                                        point_index: Some(point_index),
                                        down_x: event.x,
                                        down_y: event.y,
                                        orig_beat: point.beat,
                                        orig_value: point.value,
                                        delta_beats: 0.0,
                                        delta_value: 0.0,
                                        others,
                                    });
                                    self.auto_point.set(Some(point_index));
                                    self.auto_track.set(track.id);
                                }
                            }
                            if found.is_none() {
                                let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                                let value =
                                    min_value + span * (1.0 - ((local_y - lane_top - 4.0) / inner));
                                self.auto_track.set(track.id);
                                found = Some(AutoEdit {
                                    track_id: track.id,
                                    lane,
                                    point_index: None,
                                    down_x: event.x,
                                    down_y: event.y,
                                    orig_beat: beat,
                                    orig_value: value.clamp(min_value, max_value),
                                    delta_beats: 0.0,
                                    delta_value: 0.0,
                                    others: Vec::new(),
                                });
                            }
                        }
                        if let Some(edit) = found {
                            self.auto_edit = Some(edit);
                            return true;
                        }
                        return false;
                    } else {
                        // Provisional until the click threshold is crossed:
                        // a clip press selects immediately (parity) and
                        // arms a move; empty space arms a seek.
                        self.seeking = true;
                        self.down_x = event.x;
                        self.down_y = event.y;
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        self.down_clip = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        );
                        match self.down_clip {
                            Some((track_id, clip_id)) => {
                                let previous_selection = self.selected_clip.get();
                                let handles_visible = previous_selection
                                    == Some((track_id, clip_id))
                                    || (previous_selection.is_none()
                                        && self.piano_track.get() == track_id);
                                let track = tracks.iter().find(|track| track.id == track_id);
                                let clip = track.and_then(|track| {
                                    track.clips.iter().find(|clip| clip.id == clip_id)
                                });
                                if event.modifiers.shift {
                                    // Shift-click toggles this clip in the
                                    // multi-selection; no drag is armed.
                                    let key = (track_id, clip_id);
                                    let mut effective = self.selected_clips.get();
                                    if let Some(primary) = self.selected_clip.get() {
                                        if !effective.contains(&primary) {
                                            effective.push(primary);
                                        }
                                    }
                                    let toggled_on = if effective.contains(&key) {
                                        effective.retain(|candidate| *candidate != key);
                                        false
                                    } else {
                                        effective.push(key);
                                        true
                                    };
                                    let mut ordered: Vec<(u32, i32)> = Vec::new();
                                    for candidate_track in &tracks {
                                        for candidate_clip in &candidate_track.clips {
                                            let candidate = (candidate_track.id, candidate_clip.id);
                                            if effective.contains(&candidate) {
                                                ordered.push(candidate);
                                            }
                                        }
                                    }
                                    let primary = if toggled_on {
                                        Some(key)
                                    } else {
                                        ordered.first().copied()
                                    };
                                    let count = ordered.len();
                                    self.selected_clips.set(ordered);
                                    self.selected_clip.set(primary);
                                    let primary_clip = primary.and_then(|(pt, pc)| {
                                        tracks.iter().find(|track| track.id == pt).and_then(
                                            |track| track.clips.iter().find(|clip| clip.id == pc),
                                        )
                                    });
                                    self.selected_midi_onsets
                                        .set(primary_clip.and_then(|clip| clip.midi_onsets));
                                    if primary_clip.is_some_and(|clip| clip.midi) {
                                        if let Some((pt, _)) = primary {
                                            self.piano_track.set(pt);
                                        }
                                    }
                                    self.status.set(format!("{count} CLIPS SELECTED"));
                                    // Release must not run the empty-space
                                    // Seek arm, which clears the selection.
                                    self.seeking = false;
                                    return true;
                                }
                                // A plain press resets any multi-selection,
                                // unless it grabbed a clip inside one: then
                                // the full effective selection is kept (so
                                // the grabbed clip becoming primary does not
                                // drop the previous primary) and the drag
                                // group-moves it.
                                let grabbed_key = (track_id, clip_id);
                                let mut effective_selection = self.selected_clips.get();
                                if let Some(primary) = previous_selection {
                                    if !effective_selection.contains(&primary) {
                                        effective_selection.push(primary);
                                    }
                                }
                                if effective_selection.contains(&grabbed_key)
                                    && effective_selection.len() > 1
                                {
                                    self.selected_clips.set(effective_selection);
                                } else {
                                    self.selected_clips.set(Vec::new());
                                }
                                self.selected_clip.set(Some(grabbed_key));
                                self.selected_midi_onsets
                                    .set(clip.and_then(|clip| clip.midi_onsets));
                                // A locked press on a comp row says so
                                // (the `Hold` arm below still owns the
                                // locked arrangement, so no drag arms).
                                if self.arrange_locked.get()
                                    && self
                                        .comp_lane_hit(&tracks, event.x as f32, event.y as f32)
                                        .is_some()
                                {
                                    self.status.set("COMP SWIPE: ARRANGE LOCKED".to_owned());
                                }
                                match clip {
                                    Some(_) if self.arrange_locked.get() => {
                                        self.down_mode = LaneDrag::Hold
                                    }
                                    Some(clip) if clip.locked => self.down_mode = LaneDrag::Hold,
                                    Some(clip) if clip.midi => {
                                        self.piano_track.set(track_id);
                                        // Comp-lane swipe outranks the span move
                                        // (batch 422): a press on a lane-take row
                                        // segments that take instead of moving
                                        // the span clip, exactly like audio clips.
                                        if self.try_arm_comp_lane_drag(
                                            &tracks, &event, track_id, clip_id, clip,
                                        ) {
                                            return true;
                                        }
                                        self.down_mode = LaneDrag::Hold;
                                        if let Some(onsets) = clip.midi_onsets {
                                            self.down_mode = LaneDrag::Move;
                                            self.move_clip = Some((track_id, clip_id));
                                            self.move_copy = event.modifiers.control
                                                || event.modifiers.super_key;
                                            self.move_start_beat = clip.start_beat;
                                            self.move_delta_beats = 0.0;
                                            self.move_midi_onsets = Some(onsets);
                                            self.move_destination = Some(track_id);
                                        }
                                    }
                                    Some(clip) => {
                                        // Fade/gain handles stay Audio/Vocal-
                                        // only; edge zones trim on those lanes
                                        // plus Video (the generic region trim
                                        // committer is kind-agnostic); the body
                                        // moves.
                                        let audio_lane = track.is_some_and(|track| {
                                            matches!(track.kind.as_str(), "Audio" | "Vocal")
                                        });
                                        let trim_lane = track.is_some_and(|track| {
                                            matches!(
                                                track.kind.as_str(),
                                                "Audio" | "Vocal" | "Video"
                                            )
                                        });
                                        let lane = if self.arrange_geometry.lane_height > 0.0 {
                                            (((event.y as f32
                                                - self.arrange_geometry.ruler_height)
                                                / self.arrange_geometry.lane_height)
                                                .floor()
                                                .max(0.0))
                                                as usize
                                        } else {
                                            0
                                        };
                                        let (lane_top, lane_height) =
                                            self.arrange_geometry.clip_lane(
                                                lane,
                                                track.is_some_and(ArrangeTrack::has_mixed_clips),
                                                clip.midi,
                                            );
                                        // Fade handles sit on the clip's top edge
                                        // and are the first, most precise targets
                                        // (they overlap the trim corners).
                                        if audio_lane
                                            && handles_visible
                                            && !self.arrange_locked.get()
                                        {
                                            if let Some(edge) = clip_fade_handle_at(
                                                &self.arrange_geometry,
                                                lane_top,
                                                lane_height,
                                                clip,
                                                event.x as f32,
                                                event.y as f32,
                                            ) {
                                                self.down_mode = LaneDrag::FadeDrag;
                                                self.clip_fade_drag = Some((
                                                    track_id,
                                                    clip_id,
                                                    edge,
                                                    (clip.fade_in, clip.fade_out),
                                                    event.x,
                                                    (clip.length_beats
                                                        * self.arrange_geometry.px_per_beat)
                                                        .max(4.0)
                                                        - 2.0,
                                                ));
                                                return true;
                                            }
                                            if clip_gain_handle_at(
                                                &self.arrange_geometry,
                                                lane_top,
                                                lane_height,
                                                clip,
                                                event.x as f32,
                                                event.y as f32,
                                            ) {
                                                self.down_mode = LaneDrag::GainDrag;
                                                self.clip_gain_drag = Some((
                                                    track_id,
                                                    clip_id,
                                                    clip.gain,
                                                    event.y,
                                                    (lane_height - 4.0).clamp(2.0, 42.0),
                                                ));
                                                return true;
                                            }
                                        }
                                        let edge = trim_lane.then(|| {
                                            trim_edge_at(
                                                &self.arrange_geometry,
                                                clip,
                                                event.x as f32,
                                            )
                                        });
                                        let edge = edge.flatten();
                                        match edge {
                                            Some(TrimEdge::Left) => {
                                                self.down_mode = LaneDrag::TrimLeft;
                                                self.trim_clip = Some((track_id, clip_id));
                                                self.trim_edge = TrimEdge::Left;
                                                self.trim_delta_beats = 0.0;
                                            }
                                            Some(TrimEdge::Right) => {
                                                self.down_mode = LaneDrag::TrimRight;
                                                self.trim_clip = Some((track_id, clip_id));
                                                self.trim_edge = TrimEdge::Right;
                                                self.trim_delta_beats = 0.0;
                                            }
                                            None => {
                                                // Comp-lane swipe (Cubase lane
                                                // gesture): a body press on a
                                                // take sub-row arms a swipe drag
                                                // instead of a move/slip. It is
                                                // checked only here — after the
                                                // fade/gain handles above and in
                                                // the no-trim-edge branch — so it
                                                // never steals a trim, a fade or
                                                // a gain grab; Alt keeps its slip
                                                // meaning. The press must land
                                                // inside the take's own span (the
                                                // core refuses ranges outside
                                                // it), and a locked clip never
                                                // reaches this arm (Hold above).
                                                if self.try_arm_comp_lane_drag(
                                                    &tracks, &event, track_id, clip_id, clip,
                                                ) {
                                                    return true;
                                                }
                                                // Alt holds the body: slip the inside
                                                // source media while the layout stays
                                                // fixed (Cubase convention). Only 1:1
                                                // (unwarped) regions may slip; warped
                                                // ones fall through to move.
                                                if event.modifiers.alt
                                                    && (f64::from(clip.warp_ratio) - 1.0).abs()
                                                        < 1.0e-9
                                                {
                                                    self.down_mode = LaneDrag::Slip;
                                                    self.slip_clip = Some((track_id, clip_id));
                                                    self.slip_down_x = event.x;
                                                    self.slip_delta_beats = 0.0;
                                                } else {
                                                    self.down_mode = LaneDrag::Move;
                                                    self.move_clip = Some((track_id, clip_id));
                                                    self.move_copy = event.modifiers.control
                                                        || event.modifiers.super_key;
                                                    self.move_start_beat = clip.start_beat;
                                                    self.move_delta_beats = 0.0;
                                                    self.move_destination = Some(track_id);
                                                    self.move_audio_across_tracks =
                                                        clip.sync_group == 0;
                                                }
                                            }
                                        }
                                    }
                                    None => self.down_mode = LaneDrag::Seek,
                                }
                            }
                            None => {
                                if event.modifiers.shift {
                                    // Shift-drag on empty lanes marquees
                                    // clips instead of seeking.
                                    self.arrange_marquee =
                                        Some((event.x, event.y, event.x, event.y));
                                    self.down_mode = LaneDrag::Hold;
                                } else {
                                    self.down_mode = LaneDrag::Seek;
                                }
                            }
                        }
                        true
                    }
                
    
})()
