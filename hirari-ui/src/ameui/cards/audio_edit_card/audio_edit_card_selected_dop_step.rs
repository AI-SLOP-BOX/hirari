(|| {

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
                    "invert_phase" => "PHASE INVERT".to_owned(),
                    "swap_channels" => "SWAP L/R".to_owned(),
                    "time_stretch" => format!("TIME STRETCH x{:.2}", parameter),
                    "mono" | "mono_sum" => "MONO SUM".to_owned(),
                    "stereo_width" => format!("STEREO WIDTH x{:.2}", parameter),
                    "normalize_loudness" | "normalize_lufs" | "loudness_normalize" | "lufs" => {
                        format!("NORMALIZE {:.1} LUFS", parameter)
                    }
                    "high_pass" | "highpass" | "hpf" => {
                        format!("HIGH-PASS {:.0} Hz", parameter)
                    }
                    "low_pass" | "lowpass" | "lpf" => {
                        format!("LOW-PASS {:.0} Hz", parameter)
                    }
                    "band_pass" | "bandpass" | "bpf" => {
                        format!("BAND-PASS {:.0} Hz", parameter)
                    }
                    "notch" | "band_stop" | "bandstop" => {
                        format!("NOTCH {:.0} Hz", parameter)
                    }
                    other => format!("{} {:.2}", other.to_uppercase(), parameter),
                };
                let parameterizable = matches!(
                    operation.as_str(),
                    "gain"
                        | "gain_db"
                        | "region_gain"
                        | "normalize"
                        | "normalize_peak"
                        | "normalize_peak_to"
                        | "pitch_shift"
                        | "pitchshift"
                        | "pitch-shift"
                        | "pitch"
                        | "pitch_shift_formant"
                        | "pitch_shift_preserve_formant"
                        | "pitch_preserve_formant"
                        | "formant_pitch_shift"
                        | "formant_shift"
                        | "formantshift"
                        | "formant-shift"
                        | "formant"
                        | "fade_in"
                        | "fadein"
                        | "fade-in"
                        | "fade_out"
                        | "fadeout"
                        | "fade-out"
                        | "time_stretch"
                        | "timestretch"
                        | "time-stretch"
                        | "stretch"
                        | "stereo_width"
                        | "stereowidth"
                        | "stereo-width"
                        | "width"
                        | "normalize_loudness"
                        | "normalize_lufs"
                        | "loudness_normalize"
                        | "lufs"
                        | "high_pass"
                        | "highpass"
                        | "hpf"
                        | "low_pass"
                        | "lowpass"
                        | "lpf"
                        | "band_pass"
                        | "bandpass"
                        | "bpf"
                        | "notch"
                        | "band_stop"
                        | "bandstop"
                );
                let mut row_children: Vec<View> = vec![
                    View::Caption(format!(
                        "#{step_id} {step_label}{}",
                        if *enabled { "" } else { " (BYPASS)" }
                    )),
                    toggle.into(),
                    up.into(),
                    down.into(),
                ];
                if parameterizable {
                    let param_down_core = self.core.clone();
                    let param_down_feedback = self.transport_feedback.clone();
                    let param_down = ButtonView::new("P-")
                        .content(View::Text("P-".to_owned()).font_size(10))
                        .small()
                        .secondary()
                        .action_id(format!("audioedit.dop.param_down.{step_id}"))
                        .tooltip("Decrease this DOP step's parameter by one step")
                        .on_press(move |_| {
                            let Some(core) = &param_down_core else { return };
                            param_down_feedback.set(Some(
                                if core.adjust_region_processing_step_parameter(
                                    track_id,
                                    clip_id as u32,
                                    step_id,
                                    -1,
                                ) {
                                    "DOP PARAM UPDATED".to_owned()
                                } else {
                                    "DOP PARAM LIMIT".to_owned()
                                },
                            ));
                        });
                    let param_up_core = self.core.clone();
                    let param_up_feedback = self.transport_feedback.clone();
                    let param_up = ButtonView::new("P+")
                        .content(View::Text("P+".to_owned()).font_size(10))
                        .small()
                        .secondary()
                        .action_id(format!("audioedit.dop.param_up.{step_id}"))
                        .tooltip("Increase this DOP step's parameter by one step")
                        .on_press(move |_| {
                            let Some(core) = &param_up_core else { return };
                            param_up_feedback.set(Some(
                                if core.adjust_region_processing_step_parameter(
                                    track_id,
                                    clip_id as u32,
                                    step_id,
                                    1,
                                ) {
                                    "DOP PARAM UPDATED".to_owned()
                                } else {
                                    "DOP PARAM LIMIT".to_owned()
                                },
                            ));
                        });
                    row_children.push(param_down.into());
                    row_children.push(param_up.into());
                }
                row_children.push(remove.into());
                dop_rows.push(View::wrap(6, 6, row_children));
            }
            // Dedicated width so the fade sliders read as real controls
            // and never collapse to their 48px minimum beside the buttons.
            let fade_in_slider = View::from(fade_in_slider).frame(Some(132), None);
            let fade_out_slider = View::from(fade_out_slider).frame(Some(132), None);
            let fade_cluster = vec![
                View::Caption("FADE IN".to_owned()),
                fade_in_slider,
                View::Caption("FADE OUT".to_owned()),
                fade_out_slider,
                fade_in_shape_button.into(),
                fade_out_shape_button.into(),
                loop_button.into(),
                duplicate_button.into(),
                delete_button.into(),
            ];
            let edit_cluster = vec![
                icon("audio"),
                View::Text("AUDIO EDIT".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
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
            ];
            let variaudio_cluster = vec![
                View::Caption(format!("VARIAUDIO · {va_status_label}")),
                va_analyze.into(),
                va_formants.into(),
                va_reset.into(),
                va_clear.into(),
            ];
            let top_area = View::VStack(vec![
                View::wrap(6, 6, edit_cluster),
                View::wrap(6, 6, fade_cluster),
                View::wrap(6, 6, variaudio_cluster),
            ]);
            View::Card(vec![View::VStack(vec![
                top_area,
                View::wrap(6, 6, vec![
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
            
})()
