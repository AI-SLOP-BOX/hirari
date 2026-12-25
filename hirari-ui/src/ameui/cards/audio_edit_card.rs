//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn audio_edit_card_view(&self) -> View {
        // AUDIO EDIT card (P14 partial): operate on the selected clip.
        let audio_edit_card = if let Some((track_id, clip_id)) = self.selected_clip.get() {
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
                View::HStack(va_ops_children)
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
                View::HStack(va_edit_children)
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
                View::HStack(vec![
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
                View::HStack(anch_time_children)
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
            let va_formant_row = if va_disabled {
                View::Caption(String::new())
            } else {
                View::HStack(va_formant_children)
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
                View::HStack(va_extract_children)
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
                View::HStack(va_target_children)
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
                View::HStack(va_more_children)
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
            let mut dop_rows: Vec<View> = vec![View::HStack(vec![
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
            ])];
            for (id, operation, parameter, enabled) in &dop_steps {
                let step_id = *id;
                let toggle_core = self.core.clone();
                let toggle_feedback = self.transport_feedback.clone();
                let toggle = ButtonView::new(if *enabled { "ON" } else { "OFF" })
                    .action_id(format!("audioedit.dop.toggle.{step_id}"))
                    .secondary()
                    .tooltip("Bypass or re-enable this DOP step")
                    .on_press(move |_| {
                        let Some(core) = &toggle_core else { return };
                        toggle_feedback.set(Some(
                            if core.toggle_region_processing_step(track_id, clip_id as u32, step_id)
                            {
                                "DOP STEP TOGGLED".to_owned()
                            } else {
                                "DOP TOGGLE FAILED".to_owned()
                            },
                        ));
                    });
                let up_core = self.core.clone();
                let up_feedback = self.transport_feedback.clone();
                let up = ButtonView::new("UP")
                    .action_id(format!("audioedit.dop.up.{step_id}"))
                    .secondary()
                    .tooltip("Move this DOP step earlier in the chain")
                    .on_press(move |_| {
                        let Some(core) = &up_core else { return };
                        up_feedback.set(Some(
                            if core.move_region_processing_step(
                                track_id,
                                clip_id as u32,
                                step_id,
                                -1,
                            ) {
                                "DOP STEP MOVED".to_owned()
                            } else {
                                "DOP MOVE FAILED".to_owned()
                            },
                        ));
                    });
                let down_core = self.core.clone();
                let down_feedback = self.transport_feedback.clone();
                let down = ButtonView::new("DOWN")
                    .action_id(format!("audioedit.dop.down.{step_id}"))
                    .secondary()
                    .tooltip("Move this DOP step later in the chain")
                    .on_press(move |_| {
                        let Some(core) = &down_core else { return };
                        down_feedback.set(Some(
                            if core.move_region_processing_step(
                                track_id,
                                clip_id as u32,
                                step_id,
                                1,
                            ) {
                                "DOP STEP MOVED".to_owned()
                            } else {
                                "DOP MOVE FAILED".to_owned()
                            },
                        ));
                    });
                let remove_core = self.core.clone();
                let remove_feedback = self.transport_feedback.clone();
                let remove = ButtonView::new("REMOVE")
                    .action_id(format!("audioedit.dop.remove.{step_id}"))
                    .secondary()
                    .tooltip("Remove this DOP step from the chain")
                    .on_press(move |_| {
                        let Some(core) = &remove_core else { return };
                        remove_feedback.set(Some(
                            if core.remove_region_processing_step(track_id, clip_id as u32, step_id)
                            {
                                "DOP STEP REMOVED".to_owned()
                            } else {
                                "DOP REMOVE FAILED".to_owned()
                            },
                        ));
                    });
                let step_label = match operation.as_str() {
                    "gain" => format!("GAIN {:+.2} dB", parameter),
                    "normalize" => format!("NORMALIZE {:.2} dBFS", parameter),
                    "remove_dc" => "REMOVE DC".to_owned(),
                    "silence" => "SILENCE".to_owned(),
                    "reverse" => "REVERSE".to_owned(),
                    "pitch_shift" => format!("PITCH {:+.2} st", parameter),
                    "pitch_shift_formant" => format!("PITCH(F) {:+.2} st", parameter),
                    "formant_shift" => format!("FORMANT {:+.2} st", parameter),
                    "fade_in" => format!("FADE IN {:.2} s", parameter),
                    "fade_out" => format!("FADE OUT {:.2} s", parameter),
                    other => format!("{} {:.2}", other.to_uppercase(), parameter),
                };
                dop_rows.push(View::HStack(vec![
                    View::Caption(format!(
                        "#{step_id} {step_label}{}",
                        if *enabled { "" } else { " (BYPASS)" }
                    )),
                    toggle.into(),
                    up.into(),
                    down.into(),
                    remove.into(),
                ]));
            }
            // Below ~1315px the single top row crushes the fade
            // sliders to 0px (measured at 900x600); wrap the fade
            // cluster onto its own row there, keep one row wide.
            let compact_top = self.viewport_width.get() < 1315;
            let fade_cluster = vec![
                View::Caption("FADE IN".to_owned()),
                fade_in_slider.into(),
                View::Caption("FADE OUT".to_owned()),
                fade_out_slider.into(),
                fade_in_shape_button.into(),
                fade_out_shape_button.into(),
                loop_button.into(),
                duplicate_button.into(),
                delete_button.into(),
            ];
            let main_cluster = vec![
                icon("audio"),
                View::Text("AUDIO EDIT".to_owned()),
                View::Caption(pitch_label),
                reverse_button.into(),
                pitch_down.into(),
                pitch_up.into(),
                split_button.into(),
                silence_button.into(),
                normalize_button.into(),
                remove_dc_button.into(),
                gain_up_button.into(),
                gain_down_button.into(),
                process_silence_button.into(),
                norm_to_button.into(),
                View::Caption(format!("VARIAUDIO · {va_status_label}")),
                va_analyze.into(),
                va_formants.into(),
                va_reset.into(),
                va_clear.into(),
            ];
            let top_area = if compact_top {
                View::VStack(vec![View::HStack(main_cluster), View::HStack(fade_cluster)])
            } else {
                let mut all = main_cluster;
                all.extend(fade_cluster);
                View::HStack(all)
            };
            View::Card(vec![View::VStack(vec![
                top_area,
                View::HStack(vec![
                    View::Caption(format!("HITPOINTS · {hitpoint_count}")),
                    detect_hitpoints_button.into(),
                    slice_hitpoints_button.into(),
                    clear_hitpoints_button.into(),
                ]),
                seg_row,
                va_ops_row,
                va_edit_row,
                va_anchor_row,
                va_anchor_time_row,
                va_formant_row,
                va_extract_row,
                va_target_row,
                va_more_row,
                View::VStack(dop_rows),
            ])])
        } else {
            View::Card(vec![View::HStack(vec![View::Text(
                "Select a clip in the arrangement to enable audio edits (REVERSE, PITCH±, SPLIT)."
                    .to_owned(),
            )
            .font_size(12)
            .grow(1)])])
        };

        audio_edit_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_slider_by_action(
        tree: &ame_ui::view::ViewTree,
        action: &str,
    ) -> Option<ame_ui::view::ViewId> {
        let mut nodes = vec![&tree.root];
        while let Some(node) = nodes.pop() {
            if let ame_ui::view::ViewKind::Slider { action_id, .. } = &node.kind {
                if action_id.as_deref() == Some(action) {
                    return Some(node.id);
                }
            }
            nodes.extend(&node.children);
        }
        None
    }

    #[test]
    fn locked_clip_refusals_surface_in_transport_feedback() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // 2 s of mono audio at 48 kHz so the clip spans the split beat.
        let wav = std::env::temp_dir().join(format!(
            "hirari-locked-clip-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 96_000;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for i in 0..frames {
            bytes.extend(((i % 64) as i16 * 256).to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        app.playhead_beats.set(1.0);

        // Lock the clip, then prove every engine edit refuses before any
        // UI click (probe precondition: the refusal is the engine's, not
        // a UI-side guess).
        assert!(core.set_region_locked(track, clip_id as u32, true));
        app.refresh_arrange_state(&core);
        assert!(!core.set_region_reverse(track, clip_id as u32, true));
        assert!(!core.set_region_pitch_semitones(track, clip_id as u32, 1.0));
        assert!(!core.split_region(track, clip_id as u32, 1.0));
        // NOTE: the engine does NOT refuse duplicating a locked clip (it
        // returns the new clip id), so the duplicate refusal below is
        // probed with an invalid (negative) target beat instead.
        assert_eq!(core.duplicate_region(track, clip_id as u32, -1.0), 0);
        assert!(!core.remove_region(track, clip_id as u32));
        assert!(!core.set_region_fades(track, clip_id as u32, 0.5, 0.0));

        let clips_of = |core: &HirariCore| {
            HirariAmeApp::read_arrange_tracks(core)
                .into_iter()
                .find(|item| item.id == track)
                .map(|item| item.clips)
                .unwrap_or_default()
        };
        let assert_unchanged = |core: &HirariCore| {
            let clips = clips_of(core);
            assert_eq!(clips.len(), 1, "locked clip must survive every refusal");
            assert!(!clips[0].reverse);
            assert_eq!(clips[0].pitch_semitones, 0.0);
            assert_eq!(clips[0].fade_in, 0.0);
            assert_eq!(clips[0].fade_out, 0.0);
        };
        assert_unchanged(&core);

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        for (label, expected) in [
            ("REVERSE", "Reverse clip FAILED"),
            ("PITCH+", "Pitch up FAILED"),
            ("SPLIT", "Split clip FAILED"),
            ("DELETE", "Delete clip FAILED"),
        ] {
            harness.app().transport_feedback.set(None);
            let button = harness
                .find_button(label)
                .unwrap_or_else(|| panic!("{label} button must paint"));
            assert!(harness.click_button(button).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some(expected),
                "{label} refusal must surface in transport feedback"
            );
            assert_unchanged(&core);
            harness.refresh().unwrap();
        }

        // Duplicate at an invalid (negative) playhead beat: the engine
        // refuses (0) and the refusal surfaces like the locked edits.
        harness.app().playhead_beats.set(-1.0);
        harness.app().transport_feedback.set(None);
        let duplicate = harness
            .find_button("DUPLICATE")
            .expect("duplicate button must paint");
        assert!(harness.click_button(duplicate).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Duplicate clip FAILED")
        );
        assert_unchanged(&core);
        harness.refresh().unwrap();

        // Fade slider drag on the locked clip: same refusal, deduped.
        harness.app().transport_feedback.set(None);
        let slider = find_slider_by_action(harness.tree(), "audioedit.fade_in")
            .expect("fade-in slider must paint");
        assert!(harness.drag_slider_to(slider, 0.5).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Fade in FAILED")
        );
        assert_unchanged(&core);

        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn normalize_and_remove_dc_buttons_process_selected_clip() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // Constant +8192 PCM16 mono (peak/mean +0.25) at 48 kHz.
        let wav = std::env::temp_dir().join(format!(
            "hirari-process-clip-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 4_800;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for _ in 0..frames {
            bytes.extend(8192i16.to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));

        let read_samples = |core: &HirariCore| -> Vec<f32> {
            let response = core.ara2_read_region_audio_json(track, clip_id as u32, 0, frames, 1);
            let value: serde_json::Value =
                serde_json::from_str(&response).expect("ara2 read response");
            value["samples"]
                .as_array()
                .expect("ara2 samples must be an array")
                .iter()
                .map(|sample| sample.as_f64().unwrap_or(f64::NAN) as f32)
                .collect()
        };
        let peak_of = |samples: &[f32]| {
            samples
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
        };
        assert!(
            (peak_of(&read_samples(&core)) - 0.25).abs() < 0.01,
            "seed clip peak must start at 0.25"
        );

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        // NORMALIZE: peak scales to 1.0 in place (one clip, same id),
        // and a success surfaces no failure feedback.
        harness.app().transport_feedback.set(None);
        let normalize = harness
            .find_button("NORMALIZE")
            .expect("normalize button must paint");
        assert!(harness.click_button(normalize).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            None,
            "successful normalize must not report a failure"
        );
        assert!(
            (peak_of(&read_samples(&core)) - 1.0).abs() < 0.01,
            "normalized clip peak must be ~1.0, got {}",
            peak_of(&read_samples(&core))
        );
        let clips = HirariAmeApp::read_arrange_tracks(&core)
            .into_iter()
            .find(|item| item.id == track)
            .map(|item| item.clips)
            .unwrap_or_default();
        assert_eq!(
            clips.len(),
            1,
            "normalize must process in place, not duplicate"
        );
        harness.refresh().unwrap();

        // Undo restores the seeded audio, then REMOVE DC takes the
        // constant +0.25 clip to silence.
        core.undo();
        assert!(
            (peak_of(&read_samples(&core)) - 0.25).abs() < 0.01,
            "undo must restore the original peak"
        );
        harness.refresh().unwrap();

        // Fixed-step siblings, each one undo step from the seeded
        // constant +0.25 clip: GAIN +/-3dB scales by 10^(+/-3/20),
        // NORM TO -1dB peaks at 10^(-1/20), SILENCE zeroes the span.
        for (label, expected_peak) in [
            ("GAIN +3dB", 0.25 * 10f32.powf(3.0 / 20.0)),
            ("GAIN -3dB", 0.25 * 10f32.powf(-3.0 / 20.0)),
            ("NORM TO -1dB", 10f32.powf(-1.0 / 20.0)),
        ] {
            harness.app().transport_feedback.set(None);
            let button = harness
                .find_button(label)
                .expect("process-op button must paint");
            assert!(harness.click_button(button).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                None,
                "successful {label} must not report a failure"
            );
            assert!(
                (peak_of(&read_samples(&core)) - expected_peak).abs() < 0.01,
                "{label} must peak at ~{expected_peak}, got {}",
                peak_of(&read_samples(&core))
            );
            core.undo();
            assert!(
                (peak_of(&read_samples(&core)) - 0.25).abs() < 0.01,
                "undo after {label} must restore the original peak"
            );
            harness.refresh().unwrap();
        }
        harness.app().transport_feedback.set(None);
        let silence_button = harness
            .find_button("SILENCE")
            .expect("silence button must paint");
        assert!(harness.click_button(silence_button).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            None,
            "successful SILENCE must not report a failure"
        );
        assert!(
            peak_of(&read_samples(&core)) < 0.01,
            "SILENCE must zero the clip, got peak {}",
            peak_of(&read_samples(&core))
        );
        core.undo();
        assert!(
            (peak_of(&read_samples(&core)) - 0.25).abs() < 0.01,
            "undo after SILENCE must restore the original peak"
        );
        harness.refresh().unwrap();

        harness.app().transport_feedback.set(None);
        let remove_dc = harness
            .find_button("REMOVE DC")
            .expect("remove DC button must paint");
        assert!(harness.click_button(remove_dc).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            None,
            "successful DC removal must not report a failure"
        );
        assert!(
            peak_of(&read_samples(&core)) < 0.01,
            "constant DC must be removed to ~silence, got peak {}",
            peak_of(&read_samples(&core))
        );
        harness.refresh().unwrap();

        // Locked clip: the engine refusal surfaces like the other
        // checked edits (the buttons disable only for no-clip/MIDI).
        assert!(core.set_region_locked(track, clip_id as u32, true));
        harness.app().refresh_arrange_state(&core);
        harness.refresh().unwrap();
        harness.app().transport_feedback.set(None);
        let normalize = harness
            .find_button("NORMALIZE")
            .expect("normalize button must paint");
        assert!(harness.click_button(normalize).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Normalize peak FAILED"),
            "locked-clip refusal must surface in transport feedback"
        );

        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn hitpoint_detect_and_clear_republish_the_tracks_mirror() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // 0.2 s of mono audio at 48 kHz: silence with short loud bursts,
        // so detection has real transients to find.
        let wav = std::env::temp_dir().join(format!(
            "hirari-hitpoint-mirror-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 9_600;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for i in 0..frames {
            let sample = if i % 2_400 < 24 { 16_000i16 } else { 0 };
            bytes.extend(sample.to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));

        let seed_hitpoints = |core: &HirariCore| {
            let contract =
                |source_sample: u64| hirari_core_bridge::project_contracts::HitpointContract {
                    region_id: clip_id as u32,
                    source_sample,
                    strength: 2.0,
                    manual: true,
                };
            assert!(core.set_region_hitpoints(
                track,
                clip_id as u32,
                vec![contract(1_200), contract(4_800)],
            ));
        };
        let mirrored_hitpoints = |app: &HirariAmeApp| -> Vec<u64> {
            app.tracks
                .get()
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| clip.hitpoints.clone())
                .unwrap_or_default()
        };
        let core_hitpoints = |core: &HirariCore| -> Vec<u64> {
            core.region_hitpoints(track, clip_id as u32)
                .iter()
                .map(|hitpoint| hitpoint.source_sample)
                .collect()
        };

        // Baseline: the seeded set reaches the UI mirror through a
        // forced refresh (the poll gate does not watch hitpoints).
        seed_hitpoints(&core);
        app.refresh_arrange_state(&core);
        assert_eq!(
            mirrored_hitpoints(&app),
            vec![1_200, 4_800],
            "seeded hitpoints must reach the tracks mirror"
        );

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        // CLEAR empties the core set; the press itself must republish
        // the mirror (no later poll/revision bump would).
        let clear = harness
            .find_button("CLEAR HITPOINTS")
            .expect("clear hitpoints button must paint");
        assert!(harness.click_button(clear).unwrap());
        assert!(
            core.region_hitpoints(track, clip_id as u32).is_empty(),
            "clear must empty the core set"
        );
        assert_eq!(
            mirrored_hitpoints(harness.app()),
            Vec::<u64>::new(),
            "clear must republish the tracks mirror in the same press"
        );
        harness.refresh().unwrap();

        // DETECT replaces the core set with the detected transients;
        // the mirror must end up equal to the core set, not the
        // pre-press manual set.
        seed_hitpoints(&core);
        harness.app().refresh_arrange_state(&core);
        assert_eq!(mirrored_hitpoints(harness.app()), vec![1_200, 4_800]);
        harness.refresh().unwrap();
        let detect = harness
            .find_button("DETECT HITPOINTS")
            .expect("detect hitpoints button must paint");
        assert!(harness.click_button(detect).unwrap());
        assert_eq!(
            mirrored_hitpoints(harness.app()),
            core_hitpoints(&core),
            "detect must republish the tracks mirror to the detected set"
        );

        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn dop_chain_card_builds_reorders_and_applies_the_processing_chain() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // Constant +8192 PCM16 mono (peak +0.25) at 48 kHz.
        let wav = std::env::temp_dir().join(format!(
            "hirari-dop-card-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 4_800;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for _ in 0..frames {
            bytes.extend(8192i16.to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        let read_samples = |core: &HirariCore| -> Vec<f32> {
            let response = core.ara2_read_region_audio_json(track, clip_id as u32, 0, frames, 1);
            let value: serde_json::Value =
                serde_json::from_str(&response).expect("ara2 read response");
            value["samples"]
                .as_array()
                .expect("ara2 samples must be an array")
                .iter()
                .map(|sample| sample.as_f64().unwrap_or(f64::NAN) as f32)
                .collect()
        };
        let peak_of = |samples: &[f32]| {
            samples
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
        };
        let history_step_count = |core: &HirariCore| -> usize {
            let value: serde_json::Value =
                serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                    .expect("history JSON");
            value["steps"].as_array().map_or(0, Vec::len)
        };

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1400,
                height: 2400,
            },
        )
        .unwrap();

        // Add a -6 dB gain step through the card.
        let add_gain = harness
            .find_button_by_action("audioedit.dop.add_gain")
            .expect("DOP gain button must paint");
        assert!(harness.click_button(add_gain).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP GAIN ADDED")
        );
        harness.refresh().unwrap();
        assert_eq!(history_step_count(&core), 1);

        // Add reverse, then move reverse up ahead of the gain.
        let add_reverse = harness
            .find_button_by_action("audioedit.dop.add_reverse")
            .expect("DOP reverse button must paint");
        assert!(harness.click_button(add_reverse).unwrap());
        harness.refresh().unwrap();
        assert_eq!(history_step_count(&core), 2);
        let move_up = harness
            .find_button_by_action("audioedit.dop.up.2")
            .expect("DOP up button must paint");
        assert!(harness.click_button(move_up).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP STEP MOVED")
        );
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let ids: Vec<u64> = history["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .map(|step| step["id"].as_u64().expect("id"))
            .collect();
        assert_eq!(ids, vec![2, 1]);

        // Bypass the reverse, then apply the chain: only the -6 dB gain
        // runs (constant signal makes reverse invisible, so check the peak).
        let toggle = harness
            .find_button_by_action("audioedit.dop.toggle.2")
            .expect("DOP toggle button must paint");
        assert!(harness.click_button(toggle).unwrap());
        harness.refresh().unwrap();
        let apply = harness
            .find_button_by_action("audioedit.dop.apply")
            .expect("DOP apply button must paint");
        assert!(harness.click_button(apply).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP CHAIN APPLIED")
        );
        let expected = 0.25 * 10f32.powf(-6.0 / 20.0);
        assert!(
            (peak_of(&read_samples(&core)) - expected).abs() < 0.01,
            "applied chain must scale the clip, got peak {}",
            peak_of(&read_samples(&core))
        );
        // The applied gain left the chain; the bypassed reverse remains.
        harness.refresh().unwrap();
        assert_eq!(history_step_count(&core), 1);
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        assert_eq!(history["steps"][0]["enabled"], false);

        // Undo restores the audio; DOP CLEAR removes the remaining step.
        core.undo();
        assert!((peak_of(&read_samples(&core)) - 0.25).abs() < 0.01);
        harness.refresh().unwrap();
        let clear = harness
            .find_button_by_action("audioedit.dop.clear")
            .expect("DOP clear button must paint");
        assert!(harness.click_button(clear).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP CLEARED")
        );
        harness.refresh().unwrap();
        assert_eq!(history_step_count(&core), 0);

        // A pitch step appends as pitch_shift with its semitone parameter.
        let add_pitch = harness
            .find_button_by_action("audioedit.dop.add_pitch")
            .expect("DOP pitch button must paint");
        assert!(harness.click_button(add_pitch).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP PITCH_SHIFT ADDED")
        );
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0]["operation"], "pitch_shift");
        assert_eq!(steps[0]["parameter"], 12.0);
        assert_eq!(steps[0]["enabled"], true);

        // The formant-preserving pitch button appends pitch_shift_formant.
        let add_formant = harness
            .find_button_by_action("audioedit.dop.add_pitch_formant")
            .expect("DOP formant pitch button must paint");
        assert!(harness.click_button(add_formant).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP PITCH_SHIFT_FORMANT ADDED")
        );
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[1]["operation"], "pitch_shift_formant");
        assert_eq!(steps[1]["parameter"], 12.0);

        // The formant-only shift button appends formant_shift.
        let add_formant = harness
            .find_button_by_action("audioedit.dop.add_formant")
            .expect("DOP formant button must paint");
        assert!(harness.click_button(add_formant).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP FORMANT_SHIFT ADDED")
        );
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[2]["operation"], "formant_shift");
        assert_eq!(steps[2]["parameter"], 12.0);

        // Fade steps append with their seconds parameter.
        let add_fade_in = harness
            .find_button_by_action("audioedit.dop.add_fade_in")
            .expect("DOP fade-in button must paint");
        assert!(harness.click_button(add_fade_in).unwrap());
        harness.refresh().unwrap();
        let add_fade_out = harness
            .find_button_by_action("audioedit.dop.add_fade_out")
            .expect("DOP fade-out button must paint");
        assert!(harness.click_button(add_fade_out).unwrap());
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 5);
        assert_eq!(steps[3]["operation"], "fade_in");
        assert!((steps[3]["parameter"].as_f64().expect("fade seconds") - 0.01).abs() < 1.0e-5);
        assert_eq!(steps[4]["operation"], "fade_out");
        assert!((steps[4]["parameter"].as_f64().expect("fade seconds") - 0.01).abs() < 1.0e-5);

        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn variaudio_formants_button_reports_the_segment_formant() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // 0.2 s synthetic vowel with a spectral-envelope peak near 800 Hz.
        let wav = std::env::temp_dir().join(format!(
            "hirari-formant-ui-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 9_600;
        let sample_rate = 48_000.0_f64;
        let mut amplitudes = Vec::new();
        let mut amplitude_sum = 0.0_f64;
        for harmonic in 1..80 {
            let frequency = 100.0 * harmonic as f64;
            if frequency >= sample_rate * 0.45 {
                break;
            }
            let distance = (frequency - 800.0) / 140.0;
            let amplitude = (-0.5 * distance * distance).exp() / (harmonic as f64).powf(0.3);
            amplitude_sum += amplitude;
            amplitudes.push((frequency, amplitude));
        }
        let mut bytes = Vec::with_capacity(44 + frames as usize * 2);
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for frame in 0..frames {
            let time = f64::from(frame) / sample_rate;
            let mut sample = 0.0_f64;
            for (frequency, amplitude) in &amplitudes {
                sample += amplitude * (2.0 * std::f64::consts::PI * frequency * time).sin();
            }
            let pcm = (sample / amplitude_sum * 0.8 * 32_767.0) as i16;
            bytes.extend_from_slice(&pcm.to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        assert!(core.set_region_audio_note_segment(track, clip_id as u32, 0.0, 0.2, 0.0, 0.0));

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        harness.app().transport_feedback.set(None);
        let button = harness
            .find_button_by_action("audioedit.variaudio_formants")
            .expect("formant button must paint");
        assert!(harness.click_button(button).unwrap());
        let feedback = harness
            .app()
            .transport_feedback
            .get()
            .expect("formant feedback");
        assert!(
            feedback.starts_with("FORMANTS: 1 SEGMENTS, F1 "),
            "feedback {feedback}"
        );
        assert!(feedback.ends_with(" HZ"), "feedback {feedback}");
        let _ = std::fs::remove_file(&wav);
    }
}
