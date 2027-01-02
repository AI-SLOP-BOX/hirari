(|| {

            let va_formant_row = if va_disabled {
                View::Caption(String::new())
            } else {
                View::wrap(6, 6, va_formant_children)
            };
            // Extraction + deviation scaling: render the analyzed
            // segments as MIDI notes, and scale anchor pitch deviations.
            let va_extract_core = self.core.clone();
            let va_extract_refresh = self.tracks.clone();
            let va_extract_feedback = self.transport_feedback.clone();
            let va_extract = ButtonView::new("TO MIDI")
                .action_id("audioedit.variaudio_extract_midi")
                .secondary()
                .disabled(va_empty)
                .tooltip("Create MIDI notes from every analyzed segment (nearest semitone)")
                .on_press(move |_| {
                    let Some(core) = &va_extract_core else { return };
                    match core.extract_region_audio_note_midi(track_id, clip_id as u32) {
                        Some(extracted) => {
                            va_extract_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                            va_extract_feedback
                                .set(Some(format!("VariAudio extracted: {extracted} note(s)")));
                        }
                        None => {
                            va_extract_feedback.set(Some("VariAudio extract rejected".to_owned()))
                        }
                    }
                });
            let mut va_extract_children: Vec<View> =
                vec![View::Caption("EXTRACT".to_owned()), va_extract.into()];
            for (label, factor) in [("DEV-", 0.5f64), ("DEV+", 2.0f64)] {
                let dev_core = self.core.clone();
                let dev_refresh = self.tracks.clone();
                let dev_feedback = self.transport_feedback.clone();
                let dev_segments = self.variaudio_segments.clone();
                let dev_cursor = self.variaudio_cursor.clone();
                let dev_all = self.variaudio_all.clone();
                let dev_button = ButtonView::new(label)
                    .action_id(format!("audioedit.variaudio_deviation_scale.{label}"))
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Scale the selected segment pitch deviations (x0.5 / x2)")
                    .on_press(move |_| {
                        let Some(core) = &dev_core else { return };
                        let starts =
                            va_op_starts(&dev_segments.get(), dev_cursor.get(), dev_all.get());
                        if starts.is_empty() {
                            dev_feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        match core.scale_region_audio_note_selected_pitch_deviations(
                            track_id,
                            clip_id as u32,
                            &starts,
                            factor,
                        ) {
                            Some(moved) => {
                                dev_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                dev_feedback.set(Some(format!(
                                    "VariAudio deviations scaled: {moved} segment(s)"
                                )));
                            }
                            None => dev_feedback
                                .set(Some("VariAudio deviation scale rejected".to_owned())),
                        }
                    });
                va_extract_children.push(dev_button.into());
            }
            let va_extract_row = if va_disabled {
                View::Caption(String::new())
            } else {
                View::wrap(6, 6, va_extract_children)
            };
            // Pitch/formant targets: cyclers for the target values plus
            // SET buttons applying them to the selected segments.
            let va_target_pitch = self.variaudio_target_pitch.get();
            let va_target_name = {
                let midi = va_target_pitch.round() as i32;
                const PITCH_NAMES: [&str; 12] = [
                    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
                ];
                format!(
                    "{}{}",
                    PITCH_NAMES[midi.rem_euclid(12) as usize],
                    midi.div_euclid(12) - 1
                )
            };
            let va_formant_target = self.variaudio_formant_target.get();
            let mut va_target_children: Vec<View> =
                vec![View::Caption(format!("TGT {va_target_name}"))];
            for (label, delta) in [("TGT-", -1.0f32), ("TGT+", 1.0f32)] {
                let tgt_state = self.variaudio_target_pitch.clone();
                let tgt_button = ButtonView::new(label)
                    .action_id(format!("audioedit.variaudio_target_pitch.{label}"))
                    .secondary()
                    .disabled(va_disabled)
                    .on_press(move |_| {
                        tgt_state.set((tgt_state.get() + delta).clamp(0.0, 127.0));
                    });
                va_target_children.push(tgt_button.into());
            }
            {
                let set_core = self.core.clone();
                let set_refresh = self.tracks.clone();
                let set_feedback = self.transport_feedback.clone();
                let set_segments = self.variaudio_segments.clone();
                let set_cursor = self.variaudio_cursor.clone();
                let set_all = self.variaudio_all.clone();
                let set_target = self.variaudio_target_pitch.clone();
                let set_button = ButtonView::new("SET TGT")
                    .action_id("audioedit.variaudio_pitch_target_set")
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Set selected segment base pitch to the target note")
                    .on_press(move |_| {
                        let Some(core) = &set_core else { return };
                        let starts =
                            va_op_starts(&set_segments.get(), set_cursor.get(), set_all.get());
                        if starts.is_empty() {
                            set_feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        let target = f64::from(set_target.get());
                        match core.set_region_audio_note_selected_pitch_target(
                            track_id,
                            clip_id as u32,
                            &starts,
                            target,
                        ) {
                            Some(set) => {
                                set_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                set_feedback
                                    .set(Some(format!("VariAudio pitch set: {set} segment(s)")));
                            }
                            None => {
                                set_feedback.set(Some("VariAudio pitch target rejected".to_owned()))
                            }
                        }
                    });
                va_target_children.push(set_button.into());
            }
            va_target_children.push(View::Caption(format!("FTGT {va_formant_target:+.0}¢")));
            for (label, delta) in [("FTGT-", -100.0f32), ("FTGT+", 100.0f32)] {
                let ftgt_state = self.variaudio_formant_target.clone();
                let ftgt_button = ButtonView::new(label)
                    .action_id(format!("audioedit.variaudio_target_formant.{label}"))
                    .secondary()
                    .disabled(va_disabled)
                    .on_press(move |_| {
                        ftgt_state.set((ftgt_state.get() + delta).clamp(-2400.0, 2400.0));
                    });
                va_target_children.push(ftgt_button.into());
            }
            {
                let fset_core = self.core.clone();
                let fset_refresh = self.tracks.clone();
                let fset_feedback = self.transport_feedback.clone();
                let fset_segments = self.variaudio_segments.clone();
                let fset_cursor = self.variaudio_cursor.clone();
                let fset_all = self.variaudio_all.clone();
                let fset_target = self.variaudio_formant_target.clone();
                let fset_button = ButtonView::new("SET FTGT")
                    .action_id("audioedit.variaudio_formant_target_set")
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Set selected segment formant offsets to the target cents")
                    .on_press(move |_| {
                        let Some(core) = &fset_core else { return };
                        let starts =
                            va_op_starts(&fset_segments.get(), fset_cursor.get(), fset_all.get());
                        if starts.is_empty() {
                            fset_feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        let target = f64::from(fset_target.get());
                        match core.set_region_audio_note_selected_formant_target(
                            track_id,
                            clip_id as u32,
                            &starts,
                            target,
                        ) {
                            Some(set) => {
                                fset_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                fset_feedback.set(Some(format!(
                                    "VariAudio formant set to {target:+.0}¢: {set} segment(s)"
                                )));
                            }
                            None => fset_feedback
                                .set(Some("VariAudio formant target rejected".to_owned())),
                        }
                    });
                va_target_children.push(fset_button.into());
            }
            let va_target_row = if va_disabled {
                View::Caption(String::new())
            } else {
                View::wrap(6, 6, va_target_children)
            };
            // Remaining pilots on the same selection: per-segment reset,
            // formant-deviation scaling, and formant anchor time moves.
            let mut va_more_children: Vec<View> = Vec::new();
            {
                let sr_core = self.core.clone();
                let sr_refresh = self.tracks.clone();
                let sr_feedback = self.transport_feedback.clone();
                let sr_segments = self.variaudio_segments.clone();
                let sr_cursor = self.variaudio_cursor.clone();
                let sr_all = self.variaudio_all.clone();
                let sr_button = ButtonView::new("SEG RESET")
                    .action_id("audioedit.variaudio_segment_reset")
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Reset the selected segment(s) to detected pitch/formant")
                    .on_press(move |_| {
                        let Some(core) = &sr_core else { return };
                        let starts =
                            va_op_starts(&sr_segments.get(), sr_cursor.get(), sr_all.get());
                        if starts.is_empty() {
                            sr_feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        match core.reset_region_audio_note_selected_segment(
                            track_id,
                            clip_id as u32,
                            &starts,
                        ) {
                            Some(reset) => {
                                sr_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                sr_feedback.set(Some(format!(
                                    "VariAudio segment reset: {reset} segment(s)"
                                )));
                            }
                            None => {
                                sr_feedback.set(Some("VariAudio segment reset rejected".to_owned()))
                            }
                        }
                    });
                va_more_children.push(sr_button.into());
            }
            for (label, factor) in [("FDEV-", 0.5f64), ("FDEV+", 2.0f64)] {
                let fd_core = self.core.clone();
                let fd_refresh = self.tracks.clone();
                let fd_feedback = self.transport_feedback.clone();
                let fd_segments = self.variaudio_segments.clone();
                let fd_cursor = self.variaudio_cursor.clone();
                let fd_all = self.variaudio_all.clone();
                let fd_button = ButtonView::new(label)
                    .action_id(format!(
                        "audioedit.variaudio_formant_deviation_scale.{label}"
                    ))
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Scale the selected segment formant deviations (x0.5 / x2)")
                    .on_press(move |_| {
                        let Some(core) = &fd_core else { return };
                        let starts =
                            va_op_starts(&fd_segments.get(), fd_cursor.get(), fd_all.get());
                        if starts.is_empty() {
                            fd_feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        match core.scale_region_audio_note_selected_formant_deviations(
                            track_id,
                            clip_id as u32,
                            &starts,
                            factor,
                        ) {
                            Some(moved) => {
                                fd_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                fd_feedback.set(Some(format!(
                                    "VariAudio formant deviations scaled: {moved} segment(s)"
                                )));
                            }
                            None => fd_feedback.set(Some(
                                "VariAudio formant deviation scale rejected".to_owned(),
                            )),
                        }
                    });
                va_more_children.push(fd_button.into());
            }
            for (label, sign) in [("FTIME-", -1.0f64), ("FTIME+", 1.0f64)] {
                let ft_core = self.core.clone();
                let ft_refresh = self.tracks.clone();
                let ft_feedback = self.transport_feedback.clone();
                let ft_segments = self.variaudio_segments.clone();
                let ft_cursor = self.variaudio_cursor.clone();
                let ft_anchors = self.variaudio_anchors.clone();
                let ft_acursor = self.variaudio_anchor_cursor.clone();
                let ft_snap = self.arrange_snap_division.clone();
                let ft_tempo = self.tempo.clone();
                let ft_button = ButtonView::new(label)
                    .action_id(format!("audioedit.variaudio_anchor_formant_move.{label}"))
                    .secondary()
                    .disabled(anchor_cursor_empty)
                    .tooltip("Move the current anchor along time, keeping its formant value")
                    .on_press(move |_| {
                        let Some(core) = &ft_core else { return };
                        let segments = ft_segments.get();
                        let anchors = ft_anchors.get();
                        let Some(segment) = segments.get(ft_cursor.get()) else {
                            return;
                        };
                        let Some(anchor) = anchors.get(ft_acursor.get()) else {
                            return;
                        };
                        let step_seconds = (4.0 / f64::from(ft_snap.get().max(1.0)))
                            * (60.0 / f64::from(ft_tempo.get().max(1.0)));
                        let new_position = anchor.0 + sign * step_seconds;
                        if new_position < segment.0 || new_position > segment.1 {
                            ft_feedback
                                .set(Some("VariAudio anchor formant move rejected".to_owned()));
                            return;
                        }
                        if core.move_region_audio_note_anchor(
                            track_id,
                            clip_id as u32,
                            segment.0,
                            anchor.0,
                            new_position,
                            anchor.2,
                            true,
                        ) {
                            ft_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                            ft_feedback.set(Some(format!(
                                "VariAudio anchor formant moved: {new_position:.2}s"
                            )));
                        } else {
                            ft_feedback
                                .set(Some("VariAudio anchor formant move rejected".to_owned()));
                        }
                    });
                va_more_children.push(ft_button.into());
            }
            {
                let snap_seg_core = self.core.clone();
                let snap_seg_refresh = self.tracks.clone();
                let snap_seg_feedback = self.transport_feedback.clone();
                let snap_seg_segments = self.variaudio_segments.clone();
                let snap_seg_cursor = self.variaudio_cursor.clone();
                let snap_seg_all = self.variaudio_all.clone();
                let snap_seg_snap = self.arrange_snap_division.clone();
                let snap_seg_button = ButtonView::new("SNAP")
                    .action_id("audioedit.variaudio_timing_quantize")
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Snap the selected segment boundaries to the beat grid")
                    .on_press(move |_| {
                        let Some(core) = &snap_seg_core else { return };
                        let starts = va_op_starts(
                            &snap_seg_segments.get(),
                            snap_seg_cursor.get(),
                            snap_seg_all.get(),
                        );
                        if starts.is_empty() {
                            snap_seg_feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        let grid_beats = 4.0 / f64::from(snap_seg_snap.get().max(1.0));
                        match core.quantize_region_audio_note_selected_timing(
                            track_id,
                            clip_id as u32,
                            &starts,
                            grid_beats,
                        ) {
                            Some(quantized) => {
                                snap_seg_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                snap_seg_feedback.set(Some(format!(
                                    "VariAudio timing quantized: {quantized} segment(s)"
                                )));
                            }
                            None => snap_seg_feedback
                                .set(Some("VariAudio timing quantize rejected".to_owned())),
                        }
                    });
                va_more_children.push(snap_seg_button.into());
            }
            let va_more_row = if va_disabled {
                View::Caption(String::new())
            } else {
                View::wrap(6, 6, va_more_children)
            };
            // Fades: one slider each for fade-in and fade-out, applied against
            // the layout-tracked current value on every change.
            let clip_fade_in = selected_clip
                .as_ref()
                .map(|clip| clip.fade_in.clamp(0.0, 1.0))
                .unwrap_or(0.0);
            let clip_fade_out = selected_clip
                .as_ref()
                .map(|clip| clip.fade_out.clamp(0.0, 1.0))
                .unwrap_or(0.0);
            let fade_in_core = self.core.clone();
            let fade_in_refresh = self.tracks.clone();
            let fade_in_feedback = self.transport_feedback.clone();
            let fade_out_current = clip_fade_out;
            let fade_in_slider = SliderView::new(clip_fade_in, 0.0, 1.0)
                .action_id("audioedit.fade_in")
                .on_change(move |value| {
                    let clamped = value.clamp(0.0, 1.0);
                    if let Some(core) = &fade_in_core {
                        let report = fade_in_feedback.clone();
                        // Continuous drag: only surface a changed refusal
                        // (see `note_poll_mirror_error` dedupe precedent).
                        if engine_checked(
                            core.set_region_fades(
                                track_id,
                                clip_id as u32,
                                clamped,
                                fade_out_current,
                            ),
                            "Fade in",
                            move |msg| {
                                if report.get().as_deref() != Some(msg.as_str()) {
                                    report.set(Some(msg));
                                }
                            },
                        ) {
                            fade_in_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                        }
                    }
                });
            let fade_out_core = self.core.clone();
            let fade_out_refresh = self.tracks.clone();
            let fade_out_feedback = self.transport_feedback.clone();
            let fade_in_current = clip_fade_in;
            let fade_out_slider = SliderView::new(clip_fade_out, 0.0, 1.0)
                .action_id("audioedit.fade_out")
                .on_change(move |value| {
                    let clamped = value.clamp(0.0, 1.0);
                    if let Some(core) = &fade_out_core {
                        let report = fade_out_feedback.clone();
                        if engine_checked(
                            core.set_region_fades(
                                track_id,
                                clip_id as u32,
                                fade_in_current,
                                clamped,
                            ),
                            "Fade out",
                            move |msg| {
                                if report.get().as_deref() != Some(msg.as_str()) {
                                    report.set(Some(msg));
                                }
                            },
                        ) {
                            fade_out_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                        }
                    }
                });
            // Fade-shape cyclers beside the duration sliders: one press
            // advances one edge's shape (preserving the other edge) in a
            // single undo transaction; a refusal aborts it and reports
            // through transport feedback. No/midi/locked clip, a locked
            // arrange, or a missing engine disables both buttons.
            use super::clip_inspector::{fade_shape_name, next_fade_shape};
            let clip_fade_in_shape = selected_clip
                .as_ref()
                .map(|clip| clip.fade_in_shape)
                .unwrap_or(0);
            let clip_fade_out_shape = selected_clip
                .as_ref()
                .map(|clip| clip.fade_out_shape)
                .unwrap_or(0);
            let fade_shape_disabled = clip_id <= 0
                || selected_clip
                    .as_ref()
                    .is_none_or(|clip| clip.midi || clip.locked)
                || self.arrange_locked.get()
                || self.core.is_none();
            let fade_shape_button = |is_in: bool| {
                let core = self.core.clone();
                let refresh = self.tracks.clone();
                let feedback = self.transport_feedback.clone();
                let current = if is_in {
                    clip_fade_in_shape
                } else {
                    clip_fade_out_shape
                };
                let other = if is_in {
                    clip_fade_out_shape
                } else {
                    clip_fade_in_shape
                };
                let edge = if is_in { "in" } else { "out" };
                ButtonView::new(format!(
                    "{}: {}",
                    edge.to_uppercase(),
                    fade_shape_name(current)
                ))
                .action_id(format!("audioedit.fade_{edge}_shape"))
                .secondary()
                .disabled(fade_shape_disabled)
                .tooltip(format!(
                    "FADE {edge} SHAPE · click to cycle (Linear, S-Curve, Exponential, Equal Power)"
                ))
                .on_press(move |_| {
                    let Some(core) = &core else {
                        feedback.set(Some("Fade shape unavailable: no engine".to_owned()));
                        return;
                    };
                    let next = next_fade_shape(current);
                    let (in_shape, out_shape) = if is_in { (next, other) } else { (other, next) };
                    core.begin_undo_transaction("Set Selected Clip Fade Shapes");
                    if core.set_region_fade_shapes(track_id, clip_id as u32, in_shape, out_shape) {
                        let ended =
                            end_undo_checked(&core, "Fade shape", |msg| feedback.set(Some(msg)));
                        refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                        if ended {
                            feedback.set(Some(format!(
                                "Fade {edge} shape: {}",
                                fade_shape_name(next)
                            )));
                        }
                    } else {
                        let _ = abort_undo_checked(&core, "Fade shape", |msg| {
                            feedback
                                .set(Some(format!("Fade {edge} shape change rejected · {msg}")));
                        });
                    }
                })
            };
            let fade_in_shape_button = fade_shape_button(true);
            let fade_out_shape_button = fade_shape_button(false);
            let loop_core = self.core.clone();
            let loop_refresh = self.tracks.clone();
            let loop_current = selected_clip
                .as_ref()
                .map(|clip| clip.loop_count)
                .unwrap_or(1);
            let loop_feedback = self.transport_feedback.clone();
            let loop_button = ButtonView::new(format!("LOOP {loop_current}×"))
                .action_id("audioedit.loop")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &loop_core else { return };
                    let next = match loop_current {
                        0 | 1 => 2,
                        2 => 4,
                        _ => 1,
                    };
                    let report = loop_feedback.clone();
                    if engine_checked(
                        core.set_region_loop_count(track_id, clip_id as u32, next),
                        "Set loop count",
                        move |msg| report.set(Some(msg)),
                    ) {
                        loop_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                });
            let duplicate_core = self.core.clone();
            let duplicate_refresh = self.tracks.clone();
            let duplicate_playhead = self.playhead_beats.clone();
            let duplicate_feedback = self.transport_feedback.clone();
            let duplicate_button = ButtonView::new("DUPLICATE")
                .action_id("audioedit.duplicate")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &duplicate_core else { return };
                    let beat = duplicate_playhead.get();
                    let report = duplicate_feedback.clone();
                    if engine_checked(
                        core.duplicate_region(track_id, clip_id as u32, beat) != 0,
                        "Duplicate clip",
                        move |msg| report.set(Some(msg)),
                    ) {
                        duplicate_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                });
            let delete_core = self.core.clone();
            let delete_refresh = self.tracks.clone();
            let delete_feedback = self.transport_feedback.clone();
            let delete_button = ButtonView::new("DELETE")
                .action_id("audioedit.delete")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &delete_core else { return };
                    let report = delete_feedback.clone();
                    if engine_checked(
                        core.remove_region(track_id, clip_id as u32),
                        "Delete clip",
                        move |msg| report.set(Some(msg)),
                    ) {
                        delete_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                });
            // Direct Offline Processing chain: the clip's persisted
            // processing history read from the core on every paint.
            let dop_json = self
                .core
                .as_ref()
                .map(|core| core.region_processing_history_json(track_id, clip_id as u32))
                .unwrap_or_default();
            let dop_steps: Vec<(u32, String, f64, bool)> =
                serde_json::from_str::<serde_json::Value>(&dop_json)
                    .ok()
                    .and_then(|value| value.get("steps").cloned())
                    .and_then(|steps| steps.as_array().cloned())
                    .map(|steps| {
                        steps
                            .iter()
                            .filter_map(|step| {
                                Some((
                                    step["id"].as_u64()? as u32,
                                    step["operation"].as_str()?.to_owned(),
                                    step["parameter"].as_f64()?,
                                    step["enabled"].as_bool()?,
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            let dop_next_id = dop_steps.iter().map(|(id, ..)| *id).max().unwrap_or(0) + 1;
            let add_dop_step = |label: &'static str,
                                action: &'static str,
                                operation: &'static str,
                                parameter: f32|
             -> View {
                let add_core = self.core.clone();
                let add_feedback = self.transport_feedback.clone();
                ButtonView::new(label)
                    .content(View::Text(label.to_owned()).font_size(11))
                    .action_id(action)
                    .secondary()
                    .tooltip("Append a Direct Offline Processing step to this clip's chain")
                    .on_press(move |_| {
                        let Some(core) = &add_core else {
                            add_feedback.set(Some("DOP UNAVAILABLE".to_owned()));
                            return;
                        };
                        if core.upsert_region_processing_step(
                            track_id,
                            clip_id as u32,
                            dop_next_id,
                            operation,
                            parameter,
                            true,
                        ) {
                            add_feedback
                                .set(Some(format!("DOP {} ADDED", operation.to_uppercase())));
                        } else {
                            add_feedback.set(Some("DOP ADD FAILED".to_owned()));
                        }
                    })
                    .into()
            };
            let dop_add_gain = add_dop_step("DOP +GAIN -6", "audioedit.dop.add_gain", "gain", -6.0);
            let dop_add_normalize =
                add_dop_step("DOP +NORM", "audioedit.dop.add_normalize", "normalize", 0.0);
            let dop_add_dc = add_dop_step("DOP +DC", "audioedit.dop.add_dc", "remove_dc", 0.0);
            let dop_add_reverse =
                add_dop_step("DOP +REV", "audioedit.dop.add_reverse", "reverse", 0.0);
            let dop_add_pitch = add_dop_step(
                "DOP +PITCH +12",
                "audioedit.dop.add_pitch",
                "pitch_shift",
                12.0,
            );
            let dop_add_pitch_formant = add_dop_step(
                "DOP +PITCH(F) +12",
                "audioedit.dop.add_pitch_formant",
                "pitch_shift_formant",
                12.0,
            );
            let dop_add_formant = add_dop_step(
                "DOP +FORMANT +12",
                "audioedit.dop.add_formant",
                "formant_shift",
                12.0,
            );
            let dop_add_fade_in =
                add_dop_step("DOP +FADE IN", "audioedit.dop.add_fade_in", "fade_in", 0.01);
            let dop_add_fade_out = add_dop_step(
                "DOP +FADE OUT",
                "audioedit.dop.add_fade_out",
                "fade_out",
                0.01,
            );
            let dop_add_phase =
                add_dop_step("DOP +PHASE", "audioedit.dop.add_phase", "invert_phase", 0.0);
            let dop_add_swap = add_dop_step(
                "DOP +SWAP L/R",
                "audioedit.dop.add_swap",
                "swap_channels",
                0.0,
            );
            let (dop_add_stretch_half, dop_add_stretch_double) = include!("audio_edit_card_selected_dop_stretch.rs");
            let (dop_add_mono, dop_add_width_half, dop_add_width_wide) = include!("audio_edit_card_selected_dop_stereo.rs");
            let dop_add_loudness = include!("audio_edit_card_selected_dop_loudness.rs"); let (dop_add_hpf, dop_add_lpf, dop_add_bpf, dop_add_notch) = include!("audio_edit_card_selected_dop_filters.rs");
            let dop_apply_core = self.core.clone();
            let dop_apply_feedback = self.transport_feedback.clone();
            let dop_apply_refresh = self.tracks.clone();
            let dop_apply = ButtonView::new("APPLY DOP CHAIN")
                .action_id("audioedit.dop.apply")
                .secondary()
                .tooltip("Apply the enabled DOP steps to this clip's audio in one undo step")
                .on_press(move |_| {
                    let Some(core) = &dop_apply_core else {
                        dop_apply_feedback.set(Some("DOP UNAVAILABLE".to_owned()));
                        return;
                    };
                    if core.apply_region_processing_chain(track_id, clip_id as u32) {
                        dop_apply_feedback.set(Some("DOP CHAIN APPLIED".to_owned()));
                        dop_apply_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                    } else {
                        dop_apply_feedback.set(Some("DOP CHAIN FAILED".to_owned()));
                    }
                });
            let dop_clear_core = self.core.clone();
            let dop_clear_feedback = self.transport_feedback.clone();
            let dop_clear = ButtonView::new("DOP CLEAR")
                .action_id("audioedit.dop.clear")
                .secondary()
                .tooltip("Remove every processing step from this clip's chain")
                .on_press(move |_| {
                    let Some(core) = &dop_clear_core else {
                        dop_clear_feedback.set(Some("DOP UNAVAILABLE".to_owned()));
                        return;
                    };
                    dop_clear_feedback.set(Some(
                        if core.clear_region_processing(track_id, clip_id as u32) {
                            "DOP CLEARED".to_owned()
                        } else {
                            "DOP CLEAR FAILED".to_owned()
                        },
                    ));
                });
            let dop_audition_core = self.core.clone();
            let dop_audition_feedback = self.transport_feedback.clone();
            let dop_audition = ButtonView::new("AUDITION")
                .action_id("audioedit.dop.audition")
                .secondary()
                .tooltip("Audition the enabled DOP chain through the preview sampler without applying it")
                .on_press(move |_| {
                    let Some(core) = &dop_audition_core else {
                        dop_audition_feedback.set(Some("DOP UNAVAILABLE".to_owned()));
                        return;
                    };
                    dop_audition_feedback.set(Some(
                        if core.preview_region_processing_chain(track_id, clip_id as u32) {
                            "DOP AUDITION PLAYING".to_owned()
                        } else {
                            "DOP AUDITION FAILED".to_owned()
                        },
                    ));
                });
            let dop_dry_core = self.core.clone();
            let dop_dry_feedback = self.transport_feedback.clone();
            let dop_dry = ButtonView::new("DRY")
                .action_id("audioedit.dop.audition_dry")
                .secondary()
                .tooltip("Audition the unprocessed clip audio for A/B comparison")
                .on_press(move |_| {
                    let Some(core) = &dop_dry_core else {
                        dop_dry_feedback.set(Some("DOP UNAVAILABLE".to_owned()));
                        return;
                    };
                    dop_dry_feedback.set(Some(
                        if core.preview_region_source(track_id, clip_id as u32) {
                            "DOP DRY AUDITION PLAYING".to_owned()
                        } else {
                            "DOP DRY AUDITION FAILED".to_owned()
                        },
                    ));
                });
            let mut dop_rows: Vec<View> = vec![
                View::wrap(6, 6, vec![
                    View::Caption(format!("DOP · {} STEP(S)", dop_steps.len())),
                    dop_add_gain,
                    dop_add_normalize,
                    dop_add_dc,
                    dop_add_reverse,
                    dop_add_pitch,
                    dop_add_pitch_formant,
                    dop_add_formant,
                    dop_add_fade_in,
                    dop_add_fade_out,
                    dop_apply.into(),
                    dop_clear.into(),
                ]),
                View::wrap(6, 6, vec![
                    View::Caption("DOP PROCESS".to_owned()),
                    dop_add_phase,
                    dop_add_swap,
                    dop_add_stretch_half,
                    dop_add_stretch_double,
                    dop_add_mono,
                    dop_add_width_half,
                    dop_add_width_wide,
                    dop_add_loudness, dop_add_hpf.into(), dop_add_lpf.into(), dop_add_bpf.into(), dop_add_notch.into(),
                ]),
                View::wrap(6, 6, vec![
                    View::Caption("DOP PREVIEW".to_owned()),
                    dop_audition.into(),
                    dop_dry.into(),
                ]),
            ];
    include!("audio_edit_card_selected_dop_step.rs")
})()
