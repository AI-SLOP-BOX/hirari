
impl HirariAmeApp {

    pub(crate) fn audio_edit_card_view(&self) -> View {
        if let Some((track_id, clip_id)) = self.selected_clip.get() {
            return self.audio_edit_card_selected(track_id, clip_id);
        }

            View::Card(vec![View::HStack(vec![View::Text(
                "Select a clip in the arrangement to enable audio edits (REVERSE, PITCH±, SPLIT)."
                    .to_owned(),
            )
            .font_size(12)
            .grow(1)])])
            }

    fn audio_edit_card_selected(&self, track_id: u32, clip_id: i32) -> View {


            let clips: Vec<_> = self
                .tracks
                .get()
                .iter()
                .find(|track| track.id == track_id)
                .map(|track| track.clips.clone())
                .unwrap_or_default();
            let selected_clip = clips.iter().find(|clip| clip.id == clip_id).cloned();
            let edit_core = self.core.clone();
            let edit_refresh = self.tracks.clone();
            let reverse_current = selected_clip.as_ref().map(|c| c.reverse).unwrap_or(false);
            let reverse_feedback = self.transport_feedback.clone();
            let reverse_button = ButtonView::new(if reverse_current {
                "UNREVERSE"
            } else {
                "REVERSE"
            })
            .action_id("audioedit.reverse")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &edit_core else { return };
                let report = reverse_feedback.clone();
                if engine_checked(
                    core.set_region_reverse(track_id, clip_id as u32, !reverse_current),
                    "Reverse clip",
                    move |msg| report.set(Some(msg)),
                ) {
                    edit_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                }
            });
            let pitch_label = format!(
                "PITCH: {}",
                selected_clip
                    .as_ref()
                    .map(|clip| format!("{:+.1} st", clip.pitch_semitones))
                    .unwrap_or_else(|| "?".to_owned())
            );
            let pitch_down_core = self.core.clone();
            let pitch_down_current = selected_clip
                .as_ref()
                .map(|c| c.pitch_semitones)
                .unwrap_or(0.0);
            let pitch_down_refresh = self.tracks.clone();
            let pitch_down_feedback = self.transport_feedback.clone();
            let pitch_down = ButtonView::new("PITCH-")
                .action_id("audioedit.pitch_down")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &pitch_down_core else { return };
                    let report = pitch_down_feedback.clone();
                    if engine_checked(
                        core.set_region_pitch_semitones(
                            track_id,
                            clip_id as u32,
                            pitch_down_current - 1.0,
                        ),
                        "Pitch down",
                        move |msg| report.set(Some(msg)),
                    ) {
                        pitch_down_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                });
            let pitch_up_core = self.core.clone();
            let pitch_up_current = selected_clip
                .as_ref()
                .map(|c| c.pitch_semitones)
                .unwrap_or(0.0);
            let pitch_up_refresh = self.tracks.clone();
            let pitch_up_feedback = self.transport_feedback.clone();
            let pitch_up = ButtonView::new("PITCH+")
                .action_id("audioedit.pitch_up")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &pitch_up_core else { return };
                    let report = pitch_up_feedback.clone();
                    if engine_checked(
                        core.set_region_pitch_semitones(
                            track_id,
                            clip_id as u32,
                            pitch_up_current + 1.0,
                        ),
                        "Pitch up",
                        move |msg| report.set(Some(msg)),
                    ) {
                        pitch_up_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                });
            let split_core = self.core.clone();
            let split_refresh = self.tracks.clone();
            let split_playhead = self.playhead_beats.clone();
            let split_feedback = self.transport_feedback.clone();
            let split_button = ButtonView::new("SPLIT")
                .action_id("audioedit.split")
                .primary()
                .on_press(move |_| {
                    let Some(core) = &split_core else { return };
                    let beat = split_playhead.get();
                    let report = split_feedback.clone();
                    if engine_checked(
                        core.split_region(track_id, clip_id as u32, beat),
                        "Split clip",
                        move |msg| report.set(Some(msg)),
                    ) {
                        split_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                });
            // Split at silence: engine-side decode + detect + split in one
            // undo transaction (threshold 0.02, min silence 50 ms).
            let silence_core = self.core.clone();
            let silence_refresh = self.tracks.clone();
            let silence_feedback = self.transport_feedback.clone();
            let silence_rate = self.sample_rate.clone();
            let silence_button = ButtonView::new("SPLIT SILENCE")
                .action_id("audioedit.split_silence")
                .secondary()
                .disabled(clip_id <= 0 || selected_clip.as_ref().is_some_and(|clip| clip.midi))
                .tooltip("Split this clip at every silent gap (threshold 0.02, min 50 ms)")
                .on_press(move |_| {
                    let Some(core) = &silence_core else { return };
                    let rate = silence_rate.get().round() as usize;
                    let min_length = (rate / 20).max(1);
                    let applied = core.split_region_at_silence_auto(
                        track_id,
                        clip_id as u32,
                        0.02,
                        min_length,
                    );
                    silence_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                    if applied > 0 {
                        silence_feedback.set(Some(format!("Split at silence: {applied} cut(s)")));
                    } else {
                        silence_feedback.set(Some(
                            "No silence split applied (no qualifying gaps or unsupported region)"
                                .to_owned(),
                        ));
                    }
                });
            // Process ops on this clip's source span: peak-normalize to
            // 0 dBFS and remove the per-channel DC offset (fixed-step
            // gain / silence / normalize-to siblings follow below).
            // Both swap the processed span in place inside one engine
            // undo transaction and disable exactly like SPLIT SILENCE
            // (no clip / MIDI).
            let normalize_core = self.core.clone();
            let normalize_refresh = self.tracks.clone();
            let normalize_feedback = self.transport_feedback.clone();
            let normalize_button = ButtonView::new("NORMALIZE")
                .action_id("audioedit.normalize_peak")
                .secondary()
                .disabled(clip_id <= 0 || selected_clip.as_ref().is_some_and(|clip| clip.midi))
                .tooltip("Peak-normalize this clip to 0 dBFS (peak 1.0; one undo step)")
                .on_press(move |_| {
                    let Some(core) = &normalize_core else { return };
                    let report = normalize_feedback.clone();
                    if engine_checked(
                        core.normalize_region_peak(track_id, clip_id as u32),
                        "Normalize peak",
                        move |msg| report.set(Some(msg)),
                    ) {
                        normalize_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                });
            let remove_dc_core = self.core.clone();
            let remove_dc_refresh = self.tracks.clone();
            let remove_dc_feedback = self.transport_feedback.clone();
            let remove_dc_button = ButtonView::new("REMOVE DC")
                .action_id("audioedit.remove_dc")
                .secondary()
                .disabled(clip_id <= 0 || selected_clip.as_ref().is_some_and(|clip| clip.midi))
                .tooltip("Remove the DC offset (per-channel mean) from this clip (one undo step)")
                .on_press(move |_| {
                    let Some(core) = &remove_dc_core else { return };
                    let report = remove_dc_feedback.clone();
                    if engine_checked(
                        core.remove_region_dc(track_id, clip_id as u32),
                        "Remove DC",
                        move |msg| report.set(Some(msg)),
                    ) {
                        remove_dc_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                });
            // Fixed-step siblings of the process ops above: the card
            // has no numeric-entry field idiom (pitch uses fixed
            // PITCH-/PITCH+ steps, fades use sliders bound to existing
            // clip state), so gain is a +/-3 dB pair, silence zeroes
            // the clip, and normalize-to uses a -1 dBFS preset. Same
            // disable rule and engine_checked feedback as NORMALIZE /
            // REMOVE DC; Core refuses out-of-bounds params and locked
            // clips, each as one in-place undo step.
            let gain_up_core = self.core.clone();
            let gain_up_refresh = self.tracks.clone();
            let gain_up_feedback = self.transport_feedback.clone();
            let gain_up_button = ButtonView::new("GAIN +3dB")
                .action_id("audioedit.gain_plus_3db")
                .secondary()
                .disabled(clip_id <= 0 || selected_clip.as_ref().is_some_and(|clip| clip.midi))
                .tooltip("Apply +3 dB gain to this clip (one undo step)")
                .on_press(move |_| {
                    let Some(core) = &gain_up_core else { return };
                    let report = gain_up_feedback.clone();
                    if engine_checked(
                        core.apply_region_gain_db(track_id, clip_id as u32, 3.0),
                        "Gain +3 dB",
                        move |msg| report.set(Some(msg)),
                    ) {
                        gain_up_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                });
            let gain_down_core = self.core.clone();
            let gain_down_refresh = self.tracks.clone();
            let gain_down_feedback = self.transport_feedback.clone();
            let gain_down_button = ButtonView::new("GAIN -3dB")
                .action_id("audioedit.gain_minus_3db")
                .secondary()
                .disabled(clip_id <= 0 || selected_clip.as_ref().is_some_and(|clip| clip.midi))
                .tooltip("Apply -3 dB gain to this clip (one undo step)")
                .on_press(move |_| {
                    let Some(core) = &gain_down_core else { return };
                    let report = gain_down_feedback.clone();
                    if engine_checked(
                        core.apply_region_gain_db(track_id, clip_id as u32, -3.0),
                        "Gain -3 dB",
                        move |msg| report.set(Some(msg)),
                    ) {
                        gain_down_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                });
            let process_silence_core = self.core.clone();
            let process_silence_refresh = self.tracks.clone();
            let process_silence_feedback = self.transport_feedback.clone();
            let process_silence_button = ButtonView::new("SILENCE")
                .action_id("audioedit.silence_region")
                .secondary()
                .disabled(clip_id <= 0 || selected_clip.as_ref().is_some_and(|clip| clip.midi))
                .tooltip("Zero every sample in this clip (one undo step)")
                .on_press(move |_| {
                    let Some(core) = &process_silence_core else {
                        return;
                    };
                    let report = process_silence_feedback.clone();
                    if engine_checked(
                        core.silence_region(track_id, clip_id as u32),
                        "Silence clip",
                        move |msg| report.set(Some(msg)),
                    ) {
                        process_silence_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                });
            let norm_to_core = self.core.clone();
            let norm_to_refresh = self.tracks.clone();
            let norm_to_feedback = self.transport_feedback.clone();
            let norm_to_button = ButtonView::new("NORM TO -1dB")
                .action_id("audioedit.normalize_peak_to_minus_1db")
                .secondary()
                .disabled(clip_id <= 0 || selected_clip.as_ref().is_some_and(|clip| clip.midi))
                .tooltip("Peak-normalize this clip to -1 dBFS (one undo step)")
                .on_press(move |_| {
                    let Some(core) = &norm_to_core else { return };
                    let report = norm_to_feedback.clone();
                    if engine_checked(
                        core.normalize_region_peak_to(track_id, clip_id as u32, -1.0),
                        "Normalize to -1 dBFS",
                        move |msg| report.set(Some(msg)),
                    ) {
                        norm_to_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                });
            // Hitpoints: detect transients in this clip's source, slice
            // at them, or clear the stored set. Slice is one engine undo
            // transaction in Core; detect/clear are non-undo core-mirror
            // writes, so on success they republish the UI tracks mirror
            // like the warp hitpoint drag does — hitpoint writes ride no
            // revision token the poll gate watches, so the arrange
            // mirror would otherwise keep the pre-edit set.
            let hitpoint_count = if clip_id > 0 {
                self.core
                    .as_ref()
                    .map(|core| core.region_hitpoints(track_id, clip_id as u32).len())
                    .unwrap_or(0)
            } else {
                0
            };
            let hitpoint_disabled = clip_id <= 0
                || selected_clip
                    .as_ref()
                    .is_some_and(|clip| clip.midi || clip.locked)
                || self.arrange_locked.get()
                || self.core.is_none();
            let hp_detect_core = self.core.clone();
            let hp_detect_refresh = self.tracks.clone();
            let hp_feedback = self.transport_feedback.clone();
            let hp_rate = self.sample_rate.clone();
            let detect_hitpoints_button = ButtonView::new("DETECT HITPOINTS")
                .action_id("audioedit.hitpoints_detect")
                .secondary()
                .disabled(hitpoint_disabled)
                .tooltip("Detect transients in this clip and store them as hitpoints (20 ms minimum spacing)")
                .on_press(move |_| {
                    let Some(core) = &hp_detect_core else { return };
                    let min_distance = ((hp_rate.get().round() as usize) / 50).max(1);
                    match core.detect_region_hitpoints(track_id, clip_id as u32, 0.5, min_distance) {
                        Some(count) => {
                            hp_detect_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                            hp_feedback.set(Some(format!("Hitpoints detected: {count}")));
                        }
                        None => {
                            hp_feedback.set(Some("Hitpoint detection FAILED".to_owned()));
                        }
                    }
                });
            let hp_slice_core = self.core.clone();
            let hp_slice_refresh = self.tracks.clone();
            let hp_slice_feedback = self.transport_feedback.clone();
            let slice_hitpoints_button = ButtonView::new("SLICE AT HITPOINTS")
                .action_id("audioedit.hitpoints_slice")
                .secondary()
                .disabled(hitpoint_disabled || hitpoint_count == 0)
                .tooltip("Split this clip at every stored hitpoint (one undo step)")
                .on_press(move |_| {
                    let Some(core) = &hp_slice_core else { return };
                    match core.slice_region_at_hitpoints(track_id, clip_id as u32, 0.0) {
                        Some(cuts) => {
                            hp_slice_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                            hp_slice_feedback.set(Some(format!("Sliced at {cuts} hitpoint(s)")));
                        }
                        None => {
                            hp_slice_feedback.set(Some("Slice at hitpoints FAILED".to_owned()));
                        }
                    }
                });
            let hp_clear_core = self.core.clone();
            let hp_clear_refresh = self.tracks.clone();
            let hp_clear_feedback = self.transport_feedback.clone();
            let clear_hitpoints_button = ButtonView::new("CLEAR HITPOINTS")
                .action_id("audioedit.hitpoints_clear")
                .secondary()
                .disabled(hitpoint_disabled || hitpoint_count == 0)
                .tooltip("Remove all stored hitpoints from this clip")
                .on_press(move |_| {
                    let Some(core) = &hp_clear_core else { return };
                    let report = hp_clear_feedback.clone();
                    if engine_checked(
                        core.clear_region_hitpoints(track_id, clip_id as u32),
                        "Clear hitpoints",
                        move |msg| report.set(Some(msg)),
                    ) {
                        hp_clear_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                        hp_clear_feedback.set(Some("Hitpoints cleared".to_owned()));
                    }
                });
            // VariAudio: pitch-segment analysis of this clip plus whole-
            // region reset/clear. Status mirrors the engine job state
            // (0 idle, 1 analyzing, 2 ready to finalize, 3 applied,
            // 4 failed); ANALYZE finalizes a ready job or runs the
            // synchronous analyze loop.
            let va_status_label = {
                let status = if clip_id > 0 {
                    self.core.as_ref().map(|core| {
                        core.region_audio_note_analysis_status(track_id, clip_id as u32)
                    })
                } else {
                    None
                };
                match status {
                    Some(1) => "ANALYZING",
                    Some(2) => "READY",
                    Some(3) => "APPLIED",
                    Some(4) => "FAILED",
                    _ => "NOT ANALYZED",
                }
            };
            let va_disabled = clip_id <= 0 || selected_clip.as_ref().is_some_and(|clip| clip.midi);
            let va_core = self.core.clone();
            let va_refresh = self.tracks.clone();
            let va_feedback = self.transport_feedback.clone();
            let va_analyze = ButtonView::new("ANALYZE")
                .action_id("audioedit.variaudio_analyze")
                .secondary()
                .disabled(va_disabled)
                .tooltip("VariAudio pitch analysis of this clip (finalizes a completed analysis)")
                .on_press(move |_| {
                    let Some(core) = &va_core else { return };
                    let ok =
                        if core.region_audio_note_analysis_status(track_id, clip_id as u32) == 2 {
                            core.finalize_region_audio_note_analysis(track_id, clip_id as u32)
                        } else {
                            let rate = core.get_sample_rate();
                            core.analyze_region_audio_note_segments(track_id, clip_id as u32, rate)
                        };
                    va_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                    va_feedback.set(Some(if ok {
                        "VariAudio analyzed".to_owned()
                    } else {
                        "VariAudio analysis failed".to_owned()
                    }));
                });
            let va_formants_core = self.core.clone();
            let va_formants_feedback = self.transport_feedback.clone();
            let va_formants = ButtonView::new("FORMANTS")
                .action_id("audioedit.variaudio_formants")
                .secondary()
                .disabled(va_disabled)
                .tooltip("Estimate the strongest formant peak (Hz) of every VariAudio note segment")
                .on_press(move |_| {
                    let Some(core) = &va_formants_core else {
                        return;
                    };
                    let response = core.region_audio_note_formants_json(track_id, clip_id as u32);
                    let value: serde_json::Value =
                        serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                    if value["ok"].as_bool().unwrap_or(false) {
                        let segments = value["segments"].as_array().cloned().unwrap_or_default();
                        let first = segments
                            .first()
                            .and_then(|segment| segment["formant_hz"].as_f64())
                            .unwrap_or(0.0);
                        va_formants_feedback.set(Some(format!(
                            "FORMANTS: {} SEGMENTS, F1 {:.0} HZ",
                            segments.len(),
                            first
                        )));
                    } else {
                        va_formants_feedback.set(Some(format!(
                            "FORMANTS: {}",
                            value["code"].as_str().unwrap_or("FAILED").to_uppercase()
                        )));
                    }
                });
            let va_reset_core = self.core.clone();
            let va_reset_refresh = self.tracks.clone();
            let va_reset_feedback = self.transport_feedback.clone();
            let va_reset = ButtonView::new("VA RESET")
                .action_id("audioedit.variaudio_reset")
                .secondary()
                .disabled(va_disabled)
                .tooltip("Reset every VariAudio segment to its detected pitch/formant")
                .on_press(move |_| {
                    let Some(core) = &va_reset_core else { return };
                    match core.reset_region_audio_note_segments(track_id, clip_id as u32) {
                        Some(attempted) => {
                            va_reset_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                            va_reset_feedback
                                .set(Some(format!("VariAudio reset: {attempted} segment(s)")));
                        }
                        None => va_reset_feedback.set(Some("VariAudio reset rejected".to_owned())),
                    }
                });
            let va_clear_core = self.core.clone();
            let va_clear_refresh = self.tracks.clone();
            let va_clear_feedback = self.transport_feedback.clone();
            let va_clear = ButtonView::new("VA CLEAR")
                .action_id("audioedit.variaudio_clear")
                .secondary()
                .disabled(va_disabled)
                .tooltip("Remove all VariAudio segments from this clip")
                .on_press(move |_| {
                    let Some(core) = &va_clear_core else { return };
                    let cleared = core.clear_region_audio_note_segments(track_id, clip_id as u32);
                    va_clear_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                    va_clear_feedback.set(Some(if cleared {
                        "VariAudio segments cleared".to_owned()
                    } else {
                        "VariAudio clear rejected".to_owned()
                    }));
                });
            // Per-segment VariAudio ops: cycler over the mirrored segment
            // list (ALL applies the op to every segment instead).
            let va_segments = self.variaudio_segments.get();
            let va_cursor = self
                .variaudio_cursor
                .get()
                .min(va_segments.len().saturating_sub(1));
            let va_seg_text = if va_segments.is_empty() {
                "NO SEGMENTS".to_owned()
            } else {
                let (start, end, detected, offset) = va_segments[va_cursor];
                let midi = (detected / 100.0).round() as i32;
                const PITCH_NAMES: [&str; 12] = [
                    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
                ];
                let pitch_name = format!(
                    "{}{}",
                    PITCH_NAMES[midi.rem_euclid(12) as usize],
                    midi.div_euclid(12) - 1
                );
                format!(
                    "#{} {:.2}s–{:.2}s · {} {:+.0}¢",
                    va_cursor + 1,
                    start,
                    end,
                    pitch_name,
                    offset
                )
            };
            let va_empty = va_disabled || va_segments.is_empty();
            let seg_cursor_state = self.variaudio_cursor.clone();
            let seg_list_state = self.variaudio_segments.clone();
            let seg_prev = ButtonView::new("SEG-")
                .action_id("audioedit.variaudio_prev")
                .secondary()
                .disabled(va_empty)
                .on_press(move |_| {
                    let len = seg_list_state.get().len();
                    if len > 0 {
                        seg_cursor_state.set((seg_cursor_state.get() + len - 1) % len);
                    }
                });
            let seg_next_state = self.variaudio_cursor.clone();
            let seg_next_list = self.variaudio_segments.clone();
            let seg_next = ButtonView::new("SEG+")
                .action_id("audioedit.variaudio_next")
                .secondary()
                .disabled(va_empty)
                .on_press(move |_| {
                    let len = seg_next_list.get().len();
                    if len > 0 {
                        seg_next_state.set((seg_next_state.get() + 1) % len);
                    }
                });
            let va_all_state = self.variaudio_all.clone();
            let va_all_on = self.variaudio_all.get();
            let va_all_button = ButtonView::new("ALL")
                .action_id("audioedit.variaudio_all")
                .disabled(va_empty)
                .tooltip("Apply VariAudio ops to every segment instead of the selected one")
                .on_press(move |_| {
                    va_all_state.set(!va_all_state.get());
                });
            let va_all_button = if va_all_on {
                va_all_button.primary()
            } else {
                va_all_button.secondary()
            };
            let va_op_starts = |segments: &[(f64, f64, f64, f64)], cursor: usize, all: bool| {
                if all {
                    segments.iter().map(|segment| segment.0).collect::<Vec<_>>()
                } else {
                    segments
                        .get(cursor)
                        .map(|segment| vec![segment.0])
                        .unwrap_or_default()
                }
            };
            let va_q_core = self.core.clone();
            let va_q_refresh = self.tracks.clone();
            let va_q_feedback = self.transport_feedback.clone();
            let va_q_segments = self.variaudio_segments.clone();
            let va_q_cursor = self.variaudio_cursor.clone();
            let va_q_all = self.variaudio_all.clone();
            let va_quantize = ButtonView::new("QNTZ")
                .action_id("audioedit.variaudio_quantize")
                .secondary()
                .disabled(va_empty)
                .tooltip("Snap the selected segment pitch(es) to the project scale")
                .on_press(move |_| {
                    let Some(core) = &va_q_core else { return };
                    let starts =
                        va_op_starts(&va_q_segments.get(), va_q_cursor.get(), va_q_all.get());
                    if starts.is_empty() {
                        va_q_feedback.set(Some("No VariAudio segment selected".to_owned()));
                        return;
                    }
                    match core.quantize_region_audio_note_selected_pitch(
                        track_id,
                        clip_id as u32,
                        &starts,
                    ) {
                        Some(moved) => {
                            va_q_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                            va_q_feedback
                                .set(Some(format!("VariAudio quantized: {moved} segment(s)")));
                        }
                        None => va_q_feedback.set(Some("VariAudio quantize rejected".to_owned())),
                    }
                });
            let va_f_core = self.core.clone();
            let va_f_refresh = self.tracks.clone();
            let va_f_feedback = self.transport_feedback.clone();
            let va_f_segments = self.variaudio_segments.clone();
            let va_f_cursor = self.variaudio_cursor.clone();
            let va_f_all = self.variaudio_all.clone();
            let va_flatten = ButtonView::new("FLATTEN")
                .action_id("audioedit.variaudio_flatten")
                .secondary()
                .disabled(va_empty)
                .tooltip("Flatten the selected segment pitch curve(s) to their base pitch")
                .on_press(move |_| {
                    let Some(core) = &va_f_core else { return };
                    let starts =
                        va_op_starts(&va_f_segments.get(), va_f_cursor.get(), va_f_all.get());
                    if starts.is_empty() {
                        va_f_feedback.set(Some("No VariAudio segment selected".to_owned()));
                        return;
                    }
                    match core.flatten_region_audio_note_selected_pitch(
                        track_id,
                        clip_id as u32,
                        &starts,
                    ) {
                        Some(moved) => {
                            va_f_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                            va_f_feedback
                                .set(Some(format!("VariAudio flattened: {moved} segment(s)")));
                        }
                        None => va_f_feedback.set(Some("VariAudio flatten rejected".to_owned())),
                    }
                });
            let seg_row = if va_disabled {
                View::Caption(String::new())
            } else {
                View::HStack(vec![
                    View::Caption(format!("SEGMENTS {} · {}", va_segments.len(), va_seg_text)),
                    seg_prev.into(),
                    seg_next.into(),
                    va_all_button.into(),
                    va_quantize.into(),
                    va_flatten.into(),
                ])
            };
            // Anchor smoothing + pitch shifting for the same selection.
            let va_smooth_core = self.core.clone();
            let va_smooth_refresh = self.tracks.clone();
            let va_smooth_feedback = self.transport_feedback.clone();
            let va_smooth_segments = self.variaudio_segments.clone();
            let va_smooth_cursor = self.variaudio_cursor.clone();
            let va_smooth_all = self.variaudio_all.clone();
            let va_smooth = ButtonView::new("SMOOTH")
                .action_id("audioedit.variaudio_smooth")
                .secondary()
                .disabled(va_empty)
                .tooltip("Smooth the selected segment pitch curves ([1,2,1] anchor pass)")
                .on_press(move |_| {
                    let Some(core) = &va_smooth_core else { return };
                    let starts = va_op_starts(
                        &va_smooth_segments.get(),
                        va_smooth_cursor.get(),
                        va_smooth_all.get(),
                    );
                    if starts.is_empty() {
                        va_smooth_feedback.set(Some("No VariAudio segment selected".to_owned()));
                        return;
                    }
                    match core.smooth_region_audio_note_selected_pitch(
                        track_id,
                        clip_id as u32,
                        &starts,
                    ) {
                        Some(moved) => {
                            va_smooth_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                            va_smooth_feedback
                                .set(Some(format!("VariAudio smoothed: {moved} segment(s)")));
                        }
                        None => {
                            va_smooth_feedback.set(Some("VariAudio smooth rejected".to_owned()))
                        }
                    }
                });
            let mut va_ops_children: Vec<View> = vec![va_smooth.into()];
            for (label, delta_cents) in [("PITCH-100", -100.0f64), ("PITCH+100", 100.0f64)] {
                let shift_core = self.core.clone();
                let shift_refresh = self.tracks.clone();
                let shift_feedback = self.transport_feedback.clone();
                let shift_segments = self.variaudio_segments.clone();
                let shift_cursor = self.variaudio_cursor.clone();
                let shift_all = self.variaudio_all.clone();
                let shift_button = ButtonView::new(label)
                    .action_id(format!("audioedit.variaudio_shift.{label}"))
                    .secondary()
                    .disabled(va_empty)
                    .tooltip("Shift the selected segment pitch offset by a semitone")
                    .on_press(move |_| {
                        let Some(core) = &shift_core else { return };
                        let starts = va_op_starts(
                            &shift_segments.get(),
                            shift_cursor.get(),
                            shift_all.get(),
                        );
                        if starts.is_empty() {
                            shift_feedback.set(Some("No VariAudio segment selected".to_owned()));
                            return;
                        }
                        match core.shift_region_audio_note_selected_pitch(
                            track_id,
                            clip_id as u32,
                            &starts,
                            delta_cents,
                        ) {
                            Some(moved) => {
                                shift_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                                shift_feedback.set(Some(format!(
                                    "VariAudio pitch {delta_cents:+.0}¢: {moved} segment(s)"
                                )));
                            }
                            None => shift_feedback
                                .set(Some("VariAudio pitch shift rejected".to_owned())),
                        }
                    });
                va_ops_children.push(shift_button.into());
            }
            // Segment move/duplicate: specs are built from the mirrored
            // segment list (move = snap-step delta, duplicate = just
            // past the segment end) and applied as one undo step.
            let va_move_core = self.core.clone();
            let va_move_refresh = self.tracks.clone();
            let va_move_feedback = self.transport_feedback.clone();
            let va_move_segments = self.variaudio_segments.clone();
            let va_move_cursor = self.variaudio_cursor.clone();
            let va_move_all = self.variaudio_all.clone();
            let va_move_snap = self.arrange_snap_division.clone();
            let va_move_tempo = self.tempo.clone();
    include!("audio_edit_card_selected_controls.rs")
            }

}
