(|| {

            let make_move_button = |label: &'static str, sign: f64| {
                let core = va_move_core.clone();
                let refresh = va_move_refresh.clone();
                let feedback = va_move_feedback.clone();
                let segments = va_move_segments.clone();
                let cursor = va_move_cursor.clone();
                let all = va_move_all.clone();
                let snap = va_move_snap.clone();
                let tempo = va_move_tempo.clone();
                ButtonView::new(label)
                    .action_id(format!("audioedit.variaudio_move.{label}"))
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Move the selected segment(s) by one snap step")
                    .on_press(move |_| {
                        let Some(core) = &core else { return };
                        let starts = va_op_starts(&segments.get(), cursor.get(), all.get());
                        if starts.is_empty() {
                            feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        let step_seconds = (4.0 / f64::from(snap.get().max(1.0)))
                            * (60.0 / f64::from(tempo.get().max(1.0)));
                        let specs: Vec<(f64, f64)> = starts
                            .iter()
                            .map(|start| (*start, sign * step_seconds))
                            .collect();
                        match core.move_region_audio_note_selected_segments(
                            track_id,
                            clip_id as u32,
                            &specs,
                        ) {
                            Some(moved) => {
                                refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                feedback.set(Some(format!("VariAudio moved: {moved} segment(s)")));
                            }
                            None => feedback.set(Some("VariAudio move rejected".to_owned())),
                        }
                    })
            };
            va_ops_children.push(make_move_button("MOVE-", -1.0).into());
            va_ops_children.push(make_move_button("MOVE+", 1.0).into());
            let va_dup_core = self.core.clone();
            let va_dup_refresh = self.tracks.clone();
            let va_dup_feedback = self.transport_feedback.clone();
            let va_dup_segments = self.variaudio_segments.clone();
            let va_dup_cursor = self.variaudio_cursor.clone();
            let va_dup_all = self.variaudio_all.clone();
            let va_duplicate = ButtonView::new("COPY")
                .action_id("audioedit.variaudio_duplicate")
                .secondary()
                .disabled(va_empty)
                .tooltip("Duplicate the selected segment(s) just past their ends")
                .on_press(move |_| {
                    let Some(core) = &va_dup_core else { return };
                    let segments = va_dup_segments.get();
                    let specs: Vec<(f64, f64)> = if va_dup_all.get() {
                        segments
                            .iter()
                            .map(|segment| (segment.0, segment.1 + 0.05))
                            .collect()
                    } else {
                        segments
                            .get(va_dup_cursor.get())
                            .map(|segment| vec![(segment.0, segment.1 + 0.05)])
                            .unwrap_or_default()
                    };
                    if specs.is_empty() {
                        va_dup_feedback.set(Some("No VariAudio segment selected".to_owned()));
                        return;
                    }
                    match core.duplicate_region_audio_note_selected_segments(
                        track_id,
                        clip_id as u32,
                        &specs,
                    ) {
                        Some(copied) => {
                            va_dup_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                            va_dup_feedback
                                .set(Some(format!("VariAudio duplicated: {copied} segment(s)")));
                        }
                        None => {
                            va_dup_feedback.set(Some("VariAudio duplicate rejected".to_owned()))
                        }
                    }
                });
            va_ops_children.push(va_duplicate.into());
            let va_ops_row = if va_disabled {
                View::Caption(String::new())
            } else {
                View::wrap(6, 6, va_ops_children)
            };
            // Timing pilots on the same selection: trim (fixed snap-step
            // end adjustment), warp (proportional duration scaling),
            // split at the midpoint, and join with successors.
            let va_selected_segments =
                |segments: &[(f64, f64, f64, f64)], cursor: usize, all: bool| -> Vec<(f64, f64)> {
                    if all {
                        segments
                            .iter()
                            .map(|segment| (segment.0, segment.1))
                            .collect()
                    } else {
                        segments
                            .get(cursor)
                            .map(|segment| vec![(segment.0, segment.1)])
                            .unwrap_or_default()
                    }
                };
            let mut va_edit_children: Vec<View> = Vec::new();
            {
                let trim_core = self.core.clone();
                let trim_refresh = self.tracks.clone();
                let trim_feedback = self.transport_feedback.clone();
                let trim_segments = self.variaudio_segments.clone();
                let trim_cursor = self.variaudio_cursor.clone();
                let trim_all = self.variaudio_all.clone();
                let trim_snap = self.arrange_snap_division.clone();
                let trim_tempo = self.tempo.clone();
                for (label, sign) in [("TRIM-", -1.0f64), ("TRIM+", 1.0f64)] {
                    let core = trim_core.clone();
                    let refresh = trim_refresh.clone();
                    let feedback = trim_feedback.clone();
                    let segments = trim_segments.clone();
                    let cursor = trim_cursor.clone();
                    let all = trim_all.clone();
                    let snap = trim_snap.clone();
                    let tempo = trim_tempo.clone();
                    let button = ButtonView::new(label)
                        .action_id(format!("audioedit.variaudio_trim.{label}"))
                        .secondary()
                        .disabled(va_empty)
                        .tooltip("Trim/extend the selected segment end(s) by one snap step")
                        .on_press(move |_| {
                            let Some(core) = &core else { return };
                            let selected =
                                va_selected_segments(&segments.get(), cursor.get(), all.get());
                            if selected.is_empty() {
                                feedback.set(Some("No VariAudio segment selected".to_owned()));
                                return;
                            }
                            let step_seconds = (4.0 / f64::from(snap.get().max(1.0)))
                                * (60.0 / f64::from(tempo.get().max(1.0)));
                            let specs: Vec<(f64, f64, f64)> = selected
                                .iter()
                                .map(|(start, end)| (*start, *start, end + sign * step_seconds))
                                .collect();
                            match core.trim_region_audio_note_selected_segments(
                                track_id,
                                clip_id as u32,
                                &specs,
                            ) {
                                Some(trimmed) => {
                                    refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                    feedback.set(Some(format!(
                                        "VariAudio trimmed: {trimmed} segment(s)"
                                    )));
                                }
                                None => feedback.set(Some("VariAudio trim rejected".to_owned())),
                            }
                        });
                    va_edit_children.push(button.into());
                }
            }
            {
                let warp_core = self.core.clone();
                let warp_refresh = self.tracks.clone();
                let warp_feedback = self.transport_feedback.clone();
                let warp_segments = self.variaudio_segments.clone();
                let warp_cursor = self.variaudio_cursor.clone();
                let warp_all = self.variaudio_all.clone();
                for (label, factor) in [("WARP-", 0.8f64), ("WARP+", 1.25f64)] {
                    let core = warp_core.clone();
                    let refresh = warp_refresh.clone();
                    let feedback = warp_feedback.clone();
                    let segments = warp_segments.clone();
                    let cursor = warp_cursor.clone();
                    let all = warp_all.clone();
                    let button = ButtonView::new(label)
                        .action_id(format!("audioedit.variaudio_warp.{label}"))
                        .secondary()
                        .disabled(va_empty)
                        .tooltip("Warp the selected segment duration (anchors rescale)")
                        .on_press(move |_| {
                            let Some(core) = &core else { return };
                            let selected =
                                va_selected_segments(&segments.get(), cursor.get(), all.get());
                            if selected.is_empty() {
                                feedback.set(Some("No VariAudio segment selected".to_owned()));
                                return;
                            }
                            let specs: Vec<(f64, f64, f64)> = selected
                                .iter()
                                .map(|(start, end)| {
                                    (*start, *start, start + (end - start) * factor)
                                })
                                .collect();
                            match core.warp_region_audio_note_selected_segments(
                                track_id,
                                clip_id as u32,
                                &specs,
                            ) {
                                Some(warped) => {
                                    refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                    feedback.set(Some(format!(
                                        "VariAudio warped: {warped} segment(s)"
                                    )));
                                }
                                None => feedback.set(Some("VariAudio warp rejected".to_owned())),
                            }
                        });
                    va_edit_children.push(button.into());
                }
            }
            {
                let split_core = self.core.clone();
                let split_refresh = self.tracks.clone();
                let split_feedback = self.transport_feedback.clone();
                let split_segments = self.variaudio_segments.clone();
                let split_cursor = self.variaudio_cursor.clone();
                let split_all = self.variaudio_all.clone();
                let split_button = ButtonView::new("VSPLIT")
                    .action_id("audioedit.variaudio_split")
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Split the selected segment(s) at their midpoints")
                    .on_press(move |_| {
                        let Some(core) = &split_core else { return };
                        let selected = va_selected_segments(
                            &split_segments.get(),
                            split_cursor.get(),
                            split_all.get(),
                        );
                        if selected.is_empty() {
                            split_feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        let specs: Vec<(f64, f64)> = selected
                            .iter()
                            .map(|(start, end)| (*start, (start + end) / 2.0))
                            .collect();
                        match core.split_region_audio_note_selected_segments(
                            track_id,
                            clip_id as u32,
                            &specs,
                        ) {
                            Some(split) => {
                                split_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                split_feedback
                                    .set(Some(format!("VariAudio split: {split} segment(s)")));
                            }
                            None => split_feedback.set(Some("VariAudio split rejected".to_owned())),
                        }
                    });
                va_edit_children.push(split_button.into());
            }
            {
                let join_core = self.core.clone();
                let join_refresh = self.tracks.clone();
                let join_feedback = self.transport_feedback.clone();
                let join_segments = self.variaudio_segments.clone();
                let join_cursor = self.variaudio_cursor.clone();
                let join_all = self.variaudio_all.clone();
                let join_button = ButtonView::new("JOIN")
                    .action_id("audioedit.variaudio_join")
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Join the selected segment(s) with their immediate successors")
                    .on_press(move |_| {
                        let Some(core) = &join_core else { return };
                        let starts =
                            va_op_starts(&join_segments.get(), join_cursor.get(), join_all.get());
                        if starts.is_empty() {
                            join_feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        match core.join_region_audio_note_selected_segments(
                            track_id,
                            clip_id as u32,
                            &starts,
                        ) {
                            Some(joined) => {
                                join_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                join_feedback
                                    .set(Some(format!("VariAudio joined: {joined} segment(s)")));
                            }
                            None => join_feedback.set(Some("VariAudio join rejected".to_owned())),
                        }
                    });
                va_edit_children.push(join_button.into());
            }
            let va_edit_row = if va_disabled {
                View::Caption(String::new())
            } else {
                View::wrap(6, 6, va_edit_children)
            };
            // Anchor cursor row: cycle the cycler segment anchors, add
            // one at its midpoint, remove/shift the current anchor, and
            // snap anchor curves (ALL-aware) to the project scale.
            let va_anchors = self.variaudio_anchors.get();
            let va_anchor_cursor = self
                .variaudio_anchor_cursor
                .get()
                .min(va_anchors.len().saturating_sub(1));
            let va_anchor_text = if va_anchors.is_empty() {
                "NO ANCHORS".to_owned()
            } else {
                let (position, pitch, formant) = va_anchors[va_anchor_cursor];
                format!(
                    "#{} @{position:.2}s {pitch:+.0}¢/{formant:+.0}¢",
                    va_anchor_cursor + 1
                )
            };
            let anchor_cursor_empty = va_empty || va_anchors.is_empty();
            let anch_cursor_state = self.variaudio_anchor_cursor.clone();
            let anch_list_state = self.variaudio_anchors.clone();
            let anch_prev = ButtonView::new("ANCH-")
                .action_id("audioedit.variaudio_anchor_prev")
                .secondary()
                .disabled(anchor_cursor_empty)
                .on_press(move |_| {
                    let len = anch_list_state.get().len();
                    if len > 0 {
                        anch_cursor_state.set((anch_cursor_state.get() + len - 1) % len);
                    }
                });
            let anch_next_state = self.variaudio_anchor_cursor.clone();
            let anch_next_list = self.variaudio_anchors.clone();
            let anch_next = ButtonView::new("ANCH+")
                .action_id("audioedit.variaudio_anchor_next")
                .secondary()
                .disabled(anchor_cursor_empty)
                .on_press(move |_| {
                    let len = anch_next_list.get().len();
                    if len > 0 {
                        anch_next_state.set((anch_next_state.get() + 1) % len);
                    }
                });
            let anch_add_core = self.core.clone();
            let anch_add_refresh = self.tracks.clone();
            let anch_add_feedback = self.transport_feedback.clone();
            let anch_add_segments = self.variaudio_segments.clone();
            let anch_add_cursor = self.variaudio_cursor.clone();
            let anch_add = ButtonView::new("ADD ANCH")
                .action_id("audioedit.variaudio_anchor_add")
                .secondary()
                .disabled(va_empty)
                .tooltip("Add an on-curve anchor at the selected segment midpoint")
                .on_press(move |_| {
                    let Some(core) = &anch_add_core else { return };
                    let segments = anch_add_segments.get();
                    let Some(segment) =
                        segments.get(anch_add_cursor.get().min(segments.len().saturating_sub(1)))
                    else {
                        anch_add_feedback.set(Some("No VariAudio segment selected".to_owned()));
                        return;
                    };
                    let position = (segment.0 + segment.1) / 2.0;
                    if core.set_region_audio_note_anchor(
                        track_id,
                        clip_id as u32,
                        segment.0,
                        position,
                        0.0,
                        0.0,
                    ) {
                        anch_add_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                        anch_add_feedback
                            .set(Some(format!("VariAudio anchor added at {position:.2}s")));
                    } else {
                        anch_add_feedback.set(Some("VariAudio anchor add rejected".to_owned()));
                    }
                });
            let anch_del_core = self.core.clone();
            let anch_del_refresh = self.tracks.clone();
            let anch_del_feedback = self.transport_feedback.clone();
            let anch_del_segments = self.variaudio_segments.clone();
            let anch_del_cursor = self.variaudio_cursor.clone();
            let anch_del_anchors = self.variaudio_anchors.clone();
            let anch_del_acursor = self.variaudio_anchor_cursor.clone();
            let anch_del = ButtonView::new("DEL ANCH")
                .action_id("audioedit.variaudio_anchor_remove")
                .secondary()
                .disabled(anchor_cursor_empty)
                .tooltip("Remove the current anchor")
                .on_press(move |_| {
                    let Some(core) = &anch_del_core else { return };
                    let segments = anch_del_segments.get();
                    let anchors = anch_del_anchors.get();
                    let Some(segment) = segments.get(anch_del_cursor.get()) else {
                        return;
                    };
                    let Some(anchor) = anchors.get(anch_del_acursor.get()) else {
                        return;
                    };
                    if core.remove_region_audio_note_anchor(
                        track_id,
                        clip_id as u32,
                        segment.0,
                        anchor.0,
                    ) {
                        anch_del_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                        anch_del_feedback.set(Some(format!(
                            "VariAudio anchor removed at {:.2}s",
                            anchor.0
                        )));
                    } else {
                        anch_del_feedback.set(Some("VariAudio anchor remove rejected".to_owned()));
                    }
                });
            let mut anch_shift_children: Vec<View> = Vec::new();
            for (label, delta_cents) in [("ANCH-100", -100.0f64), ("ANCH+100", 100.0f64)] {
                let shift_core = self.core.clone();
                let shift_refresh = self.tracks.clone();
                let shift_feedback = self.transport_feedback.clone();
                let shift_segments = self.variaudio_segments.clone();
                let shift_cursor = self.variaudio_cursor.clone();
                let shift_anchors = self.variaudio_anchors.clone();
                let shift_acursor = self.variaudio_anchor_cursor.clone();
                let shift_button = ButtonView::new(label)
                    .action_id(format!("audioedit.variaudio_anchor_shift.{label}"))
                    .secondary()
                    .disabled(anchor_cursor_empty)
                    .tooltip("Shift the current anchor pitch deviation by a semitone")
                    .on_press(move |_| {
                        let Some(core) = &shift_core else { return };
                        let segments = shift_segments.get();
                        let anchors = shift_anchors.get();
                        let Some(segment) = segments.get(shift_cursor.get()) else {
                            return;
                        };
                        let Some(anchor) = anchors.get(shift_acursor.get()) else {
                            return;
                        };
                        if core.set_region_audio_note_anchor(
                            track_id,
                            clip_id as u32,
                            segment.0,
                            anchor.0,
                            anchor.1 + delta_cents,
                            anchor.2,
                        ) {
                            shift_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                            shift_feedback
                                .set(Some(format!("VariAudio anchor pitch {delta_cents:+.0}¢")));
                        } else {
                            shift_feedback.set(Some("VariAudio anchor shift rejected".to_owned()));
                        }
                    });
                anch_shift_children.push(shift_button.into());
            }
            let anch_snap_core = self.core.clone();
            let anch_snap_refresh = self.tracks.clone();
            let anch_snap_feedback = self.transport_feedback.clone();
            let anch_snap_segments = self.variaudio_segments.clone();
            let anch_snap_cursor = self.variaudio_cursor.clone();
            let anch_snap_all = self.variaudio_all.clone();
            let anch_snap = ButtonView::new("SNAP ANCH")
                .action_id("audioedit.variaudio_anchor_snap")
                .secondary()
                .disabled(va_empty)
                .tooltip("Snap anchor pitch curves to the project scale")
                .on_press(move |_| {
                    let Some(core) = &anch_snap_core else { return };
                    let starts = va_op_starts(
                        &anch_snap_segments.get(),
                        anch_snap_cursor.get(),
                        anch_snap_all.get(),
                    );
                    if starts.is_empty() {
                        anch_snap_feedback.set(Some("No VariAudio segment selected".to_owned()));
                        return;
                    }
                    match core.quantize_region_audio_note_selected_anchors(
                        track_id,
                        clip_id as u32,
                        &starts,
                    ) {
                        Some(snapped) => {
                            anch_snap_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                            anch_snap_feedback.set(Some(format!(
                                "VariAudio anchors snapped: {snapped} segment(s)"
                            )));
                        }
                        None => anch_snap_feedback
                            .set(Some("VariAudio anchor snap rejected".to_owned())),
                    }
                });
            let anch_shift_minus = anch_shift_children.remove(0);
            let anch_shift_plus = anch_shift_children.remove(0);
            let va_anchor_row = if va_disabled {
                View::Caption(String::new())
            } else {
                View::wrap(6, 6, vec![
                    View::Caption(format!("ANCHORS {} · {}", va_anchors.len(), va_anchor_text)),
                    anch_prev.into(),
                    anch_next.into(),
                    anch_add.into(),
                    anch_del.into(),
                    anch_shift_minus,
                    anch_shift_plus,
                    anch_snap.into(),
                ])
            };
            // Anchor timing: nudge the current anchor by one snap step
            // (clamped to its segment) and snap every anchor position
            // on the region to the beat grid.
            let mut anch_time_children: Vec<View> = Vec::new();
            for (label, sign) in [("TIME-", -1.0f64), ("TIME+", 1.0f64)] {
                let move_core = self.core.clone();
                let move_refresh = self.tracks.clone();
                let move_feedback = self.transport_feedback.clone();
                let move_segments = self.variaudio_segments.clone();
                let move_cursor = self.variaudio_cursor.clone();
                let move_anchors = self.variaudio_anchors.clone();
                let move_acursor = self.variaudio_anchor_cursor.clone();
                let move_snap = self.arrange_snap_division.clone();
                let move_tempo = self.tempo.clone();
                let move_button = ButtonView::new(label)
                    .action_id(format!("audioedit.variaudio_anchor_move.{label}"))
                    .secondary()
                    .disabled(anchor_cursor_empty)
                    .tooltip("Move the current anchor by one snap step along time")
                    .on_press(move |_| {
                        let Some(core) = &move_core else { return };
                        let segments = move_segments.get();
                        let anchors = move_anchors.get();
                        let Some(segment) = segments.get(move_cursor.get()) else {
                            return;
                        };
                        let Some(anchor) = anchors.get(move_acursor.get()) else {
                            return;
                        };
                        let step_seconds = (4.0 / f64::from(move_snap.get().max(1.0)))
                            * (60.0 / f64::from(move_tempo.get().max(1.0)));
                        let new_position = anchor.0 + sign * step_seconds;
                        if new_position < segment.0 || new_position > segment.1 {
                            move_feedback.set(Some("VariAudio anchor move rejected".to_owned()));
                            return;
                        }
                        if core.move_region_audio_note_anchor(
                            track_id,
                            clip_id as u32,
                            segment.0,
                            anchor.0,
                            new_position,
                            anchor.1,
                            false,
                        ) {
                            move_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                            move_feedback
                                .set(Some(format!("VariAudio anchor moved: {new_position:.2}s")));
                        } else {
                            move_feedback.set(Some("VariAudio anchor move rejected".to_owned()));
                        }
                    });
                anch_time_children.push(move_button.into());
            }
            {
                let snap_time_core = self.core.clone();
                let snap_time_refresh = self.tracks.clone();
                let snap_time_feedback = self.transport_feedback.clone();
                let snap_time_snap = self.arrange_snap_division.clone();
                let snap_time_button = ButtonView::new("SNAP TIME")
                    .action_id("audioedit.variaudio_anchor_snap_time")
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Snap every anchor position on this clip to the beat grid")
                    .on_press(move |_| {
                        let Some(core) = &snap_time_core else { return };
                        let grid_beats = 4.0 / f64::from(snap_time_snap.get().max(1.0));
                        match core.quantize_region_audio_note_anchor_timing(
                            track_id,
                            clip_id as u32,
                            grid_beats,
                        ) {
                            Some(moved) => {
                                snap_time_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                snap_time_feedback
                                    .set(Some(format!("VariAudio anchor timing snapped: {moved}")));
                            }
                            None => snap_time_feedback
                                .set(Some("VariAudio anchor timing rejected".to_owned())),
                        }
                    });
                anch_time_children.push(snap_time_button.into());
            }
            let va_anchor_time_row = if va_disabled {
                View::Caption(String::new())
            } else {
                View::wrap(6, 6, anch_time_children)
            };
            // Formant ops: current-anchor formant deviation shifts plus
            // whole-selection smooth/flatten/shift pilots.
            let mut va_formant_children: Vec<View> = vec![View::Caption("FORMANT".to_owned())];
            for (label, delta_cents) in [("FORM-", -100.0f64), ("FORM+", 100.0f64)] {
                let f_core = self.core.clone();
                let f_refresh = self.tracks.clone();
                let f_feedback = self.transport_feedback.clone();
                let f_segments = self.variaudio_segments.clone();
                let f_cursor = self.variaudio_cursor.clone();
                let f_anchors = self.variaudio_anchors.clone();
                let f_acursor = self.variaudio_anchor_cursor.clone();
                let f_button = ButtonView::new(label)
                    .action_id(format!("audioedit.variaudio_anchor_formant.{label}"))
                    .secondary()
                    .disabled(anchor_cursor_empty)
                    .tooltip("Shift the current anchor formant deviation by a semitone")
                    .on_press(move |_| {
                        let Some(core) = &f_core else { return };
                        let segments = f_segments.get();
                        let anchors = f_anchors.get();
                        let Some(segment) = segments.get(f_cursor.get()) else {
                            return;
                        };
                        let Some(anchor) = anchors.get(f_acursor.get()) else {
                            return;
                        };
                        if core.set_region_audio_note_anchor(
                            track_id,
                            clip_id as u32,
                            segment.0,
                            anchor.0,
                            anchor.1,
                            anchor.2 + delta_cents,
                        ) {
                            f_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                            f_feedback
                                .set(Some(format!("VariAudio anchor formant {delta_cents:+.0}¢")));
                        } else {
                            f_feedback.set(Some("VariAudio anchor formant rejected".to_owned()));
                        }
                    });
                va_formant_children.push(f_button.into());
            }
            {
                let fs_core = self.core.clone();
                let fs_refresh = self.tracks.clone();
                let fs_feedback = self.transport_feedback.clone();
                let fs_segments = self.variaudio_segments.clone();
                let fs_cursor = self.variaudio_cursor.clone();
                let fs_all = self.variaudio_all.clone();
                let fs_button = ButtonView::new("FSMOOTH")
                    .action_id("audioedit.variaudio_formant_smooth")
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Smooth the selected segment formant anchor curves")
                    .on_press(move |_| {
                        let Some(core) = &fs_core else { return };
                        let starts =
                            va_op_starts(&fs_segments.get(), fs_cursor.get(), fs_all.get());
                        if starts.is_empty() {
                            fs_feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        match core.smooth_region_audio_note_selected_formant(
                            track_id,
                            clip_id as u32,
                            &starts,
                        ) {
                            Some(moved) => {
                                fs_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                fs_feedback.set(Some(format!(
                                    "VariAudio formant smoothed: {moved} segment(s)"
                                )));
                            }
                            None => fs_feedback
                                .set(Some("VariAudio formant smooth rejected".to_owned())),
                        }
                    });
                va_formant_children.push(fs_button.into());
            }
            {
                let ff_core = self.core.clone();
                let ff_refresh = self.tracks.clone();
                let ff_feedback = self.transport_feedback.clone();
                let ff_segments = self.variaudio_segments.clone();
                let ff_cursor = self.variaudio_cursor.clone();
                let ff_all = self.variaudio_all.clone();
                let ff_button = ButtonView::new("FFLAT")
                    .action_id("audioedit.variaudio_formant_flatten")
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Flatten the selected segment formant curves to their base")
                    .on_press(move |_| {
                        let Some(core) = &ff_core else { return };
                        let starts =
                            va_op_starts(&ff_segments.get(), ff_cursor.get(), ff_all.get());
                        if starts.is_empty() {
                            ff_feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        match core.flatten_region_audio_note_selected_formant(
                            track_id,
                            clip_id as u32,
                            &starts,
                        ) {
                            Some(moved) => {
                                ff_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                ff_feedback.set(Some(format!(
                                    "VariAudio formant flattened: {moved} segment(s)"
                                )));
                            }
                            None => ff_feedback
                                .set(Some("VariAudio formant flatten rejected".to_owned())),
                        }
                    });
                va_formant_children.push(ff_button.into());
            }
            for (label, delta_cents) in [("FSHIFT-", -100.0f64), ("FSHIFT+", 100.0f64)] {
                let sh_core = self.core.clone();
                let sh_refresh = self.tracks.clone();
                let sh_feedback = self.transport_feedback.clone();
                let sh_segments = self.variaudio_segments.clone();
                let sh_cursor = self.variaudio_cursor.clone();
                let sh_all = self.variaudio_all.clone();
                let sh_button = ButtonView::new(label)
                    .action_id(format!("audioedit.variaudio_formant_shift.{label}"))
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Shift the selected segment formant offsets by a semitone")
                    .on_press(move |_| {
                        let Some(core) = &sh_core else { return };
                        let starts =
                            va_op_starts(&sh_segments.get(), sh_cursor.get(), sh_all.get());
                        if starts.is_empty() {
                            sh_feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        match core.shift_region_audio_note_selected_formant(
                            track_id,
                            clip_id as u32,
                            &starts,
                            delta_cents,
                        ) {
                            Some(moved) => {
                                sh_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                sh_feedback.set(Some(format!(
                                    "VariAudio formant {delta_cents:+.0}¢: {moved} segment(s)"
                                )));
                            }
                            None => {
                                sh_feedback.set(Some("VariAudio formant shift rejected".to_owned()))
                            }
                        }
                    });
                va_formant_children.push(sh_button.into());
            }
    include!("audio_edit_card_selected_dop.rs")

})()
