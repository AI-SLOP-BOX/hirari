

impl HirariAmeApp {
    pub(crate) fn tempo_card_view(&self) -> View {
        // TEMPO card (global tempo editor parity): base tempo ±,
        // tap tempo, NUM±/DEN signature steppers (DEN cycles
        // 1/2/4/8/16/32) at the bar-snapped playhead, tempo-map
        // event cycler with add/remove and ramp/step mode.
        // BPM±: with a selected tempo event, nudge THAT event (ramp
        // preserved, base tempo untouched); with no selection, keep the
        // original base-tempo behavior. Events and selection are read
        // fresh at press time so graph edits made since this view was
        // built are honored.
        let make_tempo_step_button =
            |label: &'static str, action: &'static str, delta: f64| -> ame_ui::view::ButtonView {
                let core = self.core.clone();
                let base_tempo = self.tempo.clone();
                let selected = self.tempo_event_selected.clone();
                let status = self.status.clone();
                ButtonView::new(label)
                    .action_id(action)
                    .secondary()
                    .on_press(move |_| {
                        let Some(core) = &core else { return };
                        apply_tempo_step(core, &selected, &base_tempo, delta, &status);
                    })
            };
        let tempo_down = make_tempo_step_button("BPM-", "tempo.decrement", -1.0);
        let tempo_up = make_tempo_step_button("BPM+", "tempo.increment", 1.0);
        let tap_core = self.core.clone();
        let tap_taps = self.tempo_taps.clone();
        let tap_status = self.status.clone();
        let tempo_tap = ButtonView::new("TAP TEMPO")
            .action_id("tempo.tap")
            .secondary()
            .on_press(move |_| apply_tap_tempo(&tap_taps, &tap_core, &tap_status));
        // Tempo detection: analyze the selected audio clip (positive
        // region ids only; negative ids are MIDI ranges/placeholders)
        // and apply the result through the same `set_tempo` path as
        // TAP TEMPO above. Detection runs with `apply: false`, so the
        // decoded-audio analysis happens once and the returned bpm is
        // applied locally — a second `apply: true` call would re-decode
        // and re-analyze the region for the same answer.
        let detect_core = self.core.clone();
        let detect_selected_clip = self.selected_clip.clone();
        let detect_status = self.status.clone();
        let detect_tempo = self.tempo.clone();
        let tempo_detect = ButtonView::new("DETECT")
            .action_id("tempo.detect")
            .tooltip("Detect tempo from the selected clip and apply it")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &detect_core else {
                    detect_status.set("TEMPO DETECT FAILED: engine_unavailable".to_owned());
                    return;
                };
                let Some((track_id, clip_id)) = detect_selected_clip
                    .get()
                    .filter(|&(track_id, clip_id)| track_id > 0 && clip_id > 0)
                else {
                    detect_status.set("NO CLIP SELECTED FOR TEMPO DETECT".to_owned());
                    return;
                };
                let response = core.detect_region_tempo_json(track_id, clip_id as u32, false);
                match parse_tempo_detection(&response) {
                    Ok((bpm, confidence)) => {
                        if core.set_tempo(bpm as f32) {
                            detect_tempo.set(bpm as f32);
                            detect_status.set(format!(
                                "TEMPO DETECTED {bpm:.1} BPM ({:.0}%)",
                                confidence * 100.0
                            ));
                        } else {
                            detect_status.set("TEMPO DETECT FAILED: tempo_apply_failed".to_owned());
                        }
                    }
                    Err(code) => {
                        detect_status.set(format!("TEMPO DETECT FAILED: {code}"));
                    }
                }
            });
        // Time-signature controls: the displayed meter is derived
        // from the engine's event map at the playhead (never a local
        // guess), NUM/DEN steppers write at the bar-snapped playhead,
        // and DEL removes the event at that bar.
        let signature_events = self
            .core
            .as_ref()
            .map(|core| valid_time_signatures(&core.get_time_signature_events()))
            .unwrap_or_default();
        let signature_playhead_beat = self.playhead_beats.get();
        let (sig_num, sig_den) =
            time_signature_at(&signature_events, signature_playhead_beat as f32);
        let make_signature_button = |label: &'static str,
                                     action: &'static str,
                                     step: SignatureStep|
         -> ame_ui::view::ButtonView {
            let core = self.core.clone();
            let events = signature_events.clone();
            let playhead = self.playhead_beats.clone();
            let status = self.status.clone();
            ButtonView::new(label)
                .action_id(action)
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &core else { return };
                    let at = playhead.get();
                    let (num, den) = time_signature_at(&events, at as f32);
                    let (next_num, next_den) = stepped_signature(num, den, step);
                    if next_num == num && next_den == den {
                        return;
                    }
                    let beat = bar_snapped_beat(&events, at);
                    if core.set_time_signature_event(beat, next_num, next_den) {
                        status.set(format!("TS {next_num}/{next_den} @ BAR {beat:.1}"));
                    }
                })
        };
        let sig_num_down =
            make_signature_button("NUM-", "tempo.signature_num_down", SignatureStep::NumDown);
        let sig_num_up =
            make_signature_button("NUM+", "tempo.signature_num_up", SignatureStep::NumUp);
        let sig_den_button =
            make_signature_button("DEN", "tempo.signature_den_cycle", SignatureStep::DenCycle);
        let sig_del_core = self.core.clone();
        let sig_del_events = signature_events.clone();
        let sig_del_playhead = self.playhead_beats.clone();
        let sig_del_status = self.status.clone();
        let sig_del_button = ButtonView::new("DEL TS")
            .action_id("tempo.signature_delete")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &sig_del_core else { return };
                let beat = bar_snapped_beat(&sig_del_events, sig_del_playhead.get());
                remove_signature_at_beat(core, beat, &sig_del_status);
            });
        // Signature strip: one row per real signature event (no rows
        // when the engine has none). Clicking a row's label moves the
        // playhead to that event's beat — the row active at the
        // playhead is highlighted — and each row's own NUM/DEN/DEL
        // steppers act at that exact beat, so editing a non-playhead
        // event never depends on bar-snapping from elsewhere.
        let active_signature = active_signature_index(&signature_events, signature_playhead_beat);
        let make_signature_row_button = |beat: f64,
                                         label: String,
                                         action: String,
                                         step: SignatureStep|
         -> ame_ui::view::ButtonView {
            let core = self.core.clone();
            let status = self.status.clone();
            ButtonView::new(label)
                .action_id(action)
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &core else { return };
                    apply_signature_step(core, beat, step, &status);
                })
        };
        let mut signature_rows: Vec<View> = Vec::with_capacity(signature_events.len());
        for (index, (beat, numerator, denominator)) in signature_events.iter().enumerate() {
            let (beat, numerator, denominator) = (*beat, *numerator, *denominator);
            let row_core = self.core.clone();
            let row_playhead = self.playhead_beats.clone();
            let row_status = self.status.clone();
            let select_label = format!("TS {numerator}/{denominator} @ {beat:.1}");
            let select_button = ButtonView::new(select_label)
                .action_id(format!("tempo.signature_strip.{index}.select"))
                .tooltip(format!(
                    "Move the playhead to the {numerator}/{denominator} signature at {beat:.1} beats"
                ))
                .on_press(move |_| {
                    apply_signature_select(
                        row_core.as_deref(),
                        &row_playhead,
                        &row_status,
                        beat,
                        numerator,
                        denominator,
                    );
                });
            let select_button: View = if active_signature == Some(index) {
                select_button.primary().into()
            } else {
                select_button.secondary().into()
            };
            let row_num_down = make_signature_row_button(
                beat,
                format!("NUM-@{beat:.1}"),
                format!("tempo.signature_strip.{index}.num_down"),
                SignatureStep::NumDown,
            );
            let row_num_up = make_signature_row_button(
                beat,
                format!("NUM+@{beat:.1}"),
                format!("tempo.signature_strip.{index}.num_up"),
                SignatureStep::NumUp,
            );
            let row_den = make_signature_row_button(
                beat,
                format!("DEN@{beat:.1}"),
                format!("tempo.signature_strip.{index}.den_cycle"),
                SignatureStep::DenCycle,
            );
            let row_del_core = self.core.clone();
            let row_del_status = self.status.clone();
            let row_del_button = ButtonView::new(format!("DEL@{beat:.1}"))
                .action_id(format!("tempo.signature_strip.{index}.delete"))
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &row_del_core else { return };
                    remove_signature_at_beat(core, beat, &row_del_status);
                });
            signature_rows.push(View::Wrap {
                item_spacing: 4,
                line_spacing: 4,
                children: vec![
                    select_button,
                    row_num_down.into(),
                    row_num_up.into(),
                    row_den.into(),
                    row_del_button.into(),
                ],
            });
        }
        let tempo_events: Vec<(f64, f64, bool)> = self
            .core
            .as_ref()
            .map(|core| parse_tempo_events(&core.get_tempo_events()))
            .unwrap_or_default();
        let event_total = tempo_events.len();
        let event_selected = self.tempo_event_selected.get() as usize;
        let event_summary = tempo_events
            .get(event_selected)
            .map(|(beat, bpm, ramp)| {
                format!(
                    "EVT {}/{} @ {:.2}B {:.1}{}",
                    event_selected + 1,
                    event_total,
                    beat,
                    bpm,
                    if *ramp { " RAMP" } else { " STEP" }
                )
            })
            .unwrap_or_else(|| "NO EVENTS".to_owned());
        let event_selected_state = self.tempo_event_selected.clone();
        let event_prev = ButtonView::new("EV-")
            .action_id("tempo.event_prev")
            .secondary()
            .on_press(move |_| {
                let selected = event_selected_state.get();
                if selected > 0 {
                    event_selected_state.set(selected - 1);
                }
            });
        let event_vector = tempo_events.clone();
        let event_selected_state = self.tempo_event_selected.clone();
        let event_next = ButtonView::new("EV+")
            .action_id("tempo.event_next")
            .secondary()
            .on_press(move |_| {
                let selected = event_selected_state.get();
                if (selected as usize) + 1 < event_vector.len() {
                    event_selected_state.set(selected + 1);
                }
            });
        // RAMP toggle: with a selected tempo event it flips that
        // event's ramp/step in place (the label then reflects the
        // selected event); with no selection it only primes the mode
        // for NEW events (ADD EVT reads `tempo_event_ramp`).
        let ramp_priming = self.tempo_event_ramp.get();
        let ramp_label_on = selected_tempo_event(&tempo_events, self.tempo_event_selected.get())
            .map(|(_, _, ramp)| ramp)
            .unwrap_or(ramp_priming);
        let event_ramp_core = self.core.clone();
        let event_ramp_selected = self.tempo_event_selected.clone();
        let event_ramp_state = self.tempo_event_ramp.clone();
        let event_ramp_status = self.status.clone();
        let event_ramp = ButtonView::new(if ramp_label_on {
            "RAMP ON"
        } else {
            "STEP ON"
        })
        .action_id("tempo.ramp_toggle")
        .tooltip("Flip the selected tempo event between ramp and step; with no event selected, prime the mode for new events")
        .secondary()
        .on_press(move |_| {
            let Some(core) = &event_ramp_core else {
                event_ramp_state.set(!event_ramp_state.get());
                return;
            };
            apply_ramp_toggle(
                core,
                &event_ramp_selected,
                &event_ramp_state,
                &event_ramp_status,
            );
        });
        let event_core = self.core.clone();
        let event_add_playhead = self.playhead_beats.clone();
        let event_add_tempo = self.tempo.clone();
        let event_add_ramp = self.tempo_event_ramp.clone();
        let event_add_selected = self.tempo_event_selected.clone();
        let event_add_count = event_total as u32;
        let event_add = ButtonView::new("ADD EVT")
            .content(View::Text("ADD EVT".to_owned()).font_size(11))
            .action_id("tempo.event_add")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &event_core else { return };
                let beat = event_add_playhead.get().max(0.0);
                let bpm = f64::from(event_add_tempo.get());
                let ramp = event_add_ramp.get();
                if core.set_tempo_event(beat, bpm, ramp) {
                    event_add_selected.set(event_add_count);
                }
            });
        let event_del_core = self.core.clone();
        let event_del_status = self.status.clone();
        let event_del_target = tempo_events.get(event_selected).map(|(beat, _, _)| *beat);
        let event_del_button = ButtonView::new("DEL EVT")
            .action_id("tempo.event_delete")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &event_del_core else { return };
                if let Some(beat) = event_del_target {
                    let report = event_del_status.clone();
                    engine_checked(
                        core.remove_tempo_event(beat),
                        "Tempo event delete",
                        move |msg| report.set(msg),
                    );
                }
            });
        // Move the selected tempo event by one snap step (Cubase-style
        // tempo-map node nudging; refuses the base event and occupied
        // beats through the engine's move_tempo_event).
        let make_event_move_button =
            |label: &'static str, action: &'static str, direction: f64| -> View {
                let core = self.core.clone();
                let selected = self.tempo_event_selected.clone();
                let snap = self.arrange_snap_division.clone();
                let status = self.status.clone();
                ButtonView::new(label)
                    .action_id(action)
                    .secondary()
                    .tooltip("Move the selected tempo event one snap step (base event and occupied beats are refused)")
                    .on_press(move |_| {
                        let Some(core) = &core else { return };
                        let step = 4.0 / f64::from(snap.get().max(1.0));
                        let _ = apply_tempo_event_move(
                            core,
                            &selected,
                            direction * step,
                            &status,
                        );
                    })
                    .into()
            };
        let event_beat_down = make_event_move_button("BEAT-", "tempo.event_beat_prev", -1.0);
        let event_beat_up = make_event_move_button("BEAT+", "tempo.event_beat_next", 1.0);
        // Project key: root/scale cyclers over the same tonal state the
        // transport KEY readout and piano-roll scale ghosting consume.
        let key_root = self
            .core
            .as_ref()
            .map_or(0, |core| core.tonal_root().rem_euclid(12));
        let key_scale = self
            .core
            .as_ref()
            .map_or(0, |core| core.tonal_scale_type().min(10));
        let key_root_core = self.core.clone();
        let key_root_status = self.status.clone();
        let key_root_button =
            ButtonView::new(format!("ROOT: {}", KEY_ROOT_NAMES[key_root as usize]))
                .action_id("tempo.key_root_cycle")
                .tooltip("Cycle the project key root")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &key_root_core else {
                        return;
                    };
                    let next_root = (core.tonal_root().rem_euclid(12) + 1) % 12;
                    let scale = core.tonal_scale_type().min(10);
                    apply_tonal_scale(core, next_root, scale, &key_root_status);
                });
        let key_scale_core = self.core.clone();
        let key_scale_status = self.status.clone();
        let key_scale_button =
            ButtonView::new(format!("SCALE: {}", KEY_SCALE_NAMES[key_scale as usize]))
                .action_id("tempo.key_scale_cycle")
                .tooltip("Cycle the project scale")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &key_scale_core else {
                        return;
                    };
                    let root = core.tonal_root().rem_euclid(12);
                    let next_scale = (core.tonal_scale_type().min(10) + 1) % 11;
                    apply_tonal_scale(core, root, next_scale, &key_scale_status);
                });
        let key_detect_core = self.core.clone();
        let key_detect_clip = self.selected_clip.clone();
        let key_detect_status = self.status.clone();
        let key_detect_button = ButtonView::new("DETECT KEY")
            .action_id("tempo.key_detect")
            .secondary()
            .tooltip("Detect the key from the selected audio clip and apply it")
            .on_press(move |_| {
                let Some(core) = &key_detect_core else {
                    key_detect_status.set("KEY DETECT FAILED: engine_unavailable".to_owned());
                    return;
                };
                let Some((track_id, clip_id)) = key_detect_clip
                    .get()
                    .filter(|&(track_id, clip_id)| track_id > 0 && clip_id > 0)
                else {
                    key_detect_status.set("NO CLIP SELECTED FOR KEY DETECT".to_owned());
                    return;
                };
                let response = core.detect_region_key_json(track_id, clip_id as u32, false);
                let parsed: serde_json::Value = serde_json::from_str(&response).unwrap_or_default();
                if parsed["ok"].as_bool() != Some(true) {
                    let code = parsed["code"].as_str().unwrap_or("failed");
                    key_detect_status.set(format!("KEY DETECT FAILED: {code}"));
                    return;
                }
                let root = parsed["root"].as_i64().unwrap_or(0).clamp(0, 11) as i32;
                let scale = parsed["scale_type"].as_u64().unwrap_or(0).min(10) as u32;
                let confidence = parsed["confidence"].as_f64().unwrap_or(0.0);
                if apply_tonal_scale(core, root, scale, &key_detect_status) {
                    key_detect_status.set(format!(
                        "KEY DETECTED {} {} ({:.0}%)",
                        KEY_ROOT_NAMES[root as usize],
                        KEY_SCALE_NAMES[scale as usize],
                        confidence * 100.0
                    ));
                } else {
                    key_detect_status.set("KEY DETECT FAILED: key_apply_failed".to_owned());
                }
            });
        // Time Warp (Cubase-style): move the nearest barline to the
        // playhead by rewriting the preceding tempo event through Core.
        let warp_core = self.core.clone();
        let warp_measures = self.measure_starts.clone();
        let warp_playhead = self.playhead_beats.clone();
        let warp_status = self.status.clone();
        let warp_tempo = self.tempo.clone();
        let time_warp_button = ButtonView::new("WARP BAR")
            .content(View::Text("WARP BAR".to_owned()).font_size(11))
            .action_id("tempo.time_warp_bar")
            .secondary()
            .tooltip("Time warp the nearest barline to the playhead by adjusting the preceding tempo")
            .on_press(move |_| {
                let Some(core) = &warp_core else {
                    warp_status.set("TIME WARP FAILED: engine_unavailable".to_owned());
                    return;
                };
                let playhead = warp_playhead.get();
                let starts: Vec<f64> = warp_measures
                    .get()
                    .iter()
                    .map(|measure| f64::from(measure.beat))
                    .filter(|beat| beat.is_finite())
                    .collect();
                if starts.iter().any(|beat| (*beat - playhead).abs() <= 1.0e-4) {
                    warp_status.set("TIME WARP: ALREADY ON BARLINE".to_owned());
                    return;
                }
                let Some(target_beat) = starts
                    .iter()
                    .copied()
                    .filter(|beat| *beat > 1.0e-6)
                    .min_by(|a, b| {
                        (*a - playhead)
                            .abs()
                            .total_cmp(&(*b - playhead).abs())
                    })
                else {
                    warp_status.set("TIME WARP: NO BARLINE TARGET".to_owned());
                    return;
                };
                let target_sample = core.get_playhead();
                if target_sample == 0 {
                    warp_status.set("TIME WARP: PLAYHEAD AT START".to_owned());
                    return;
                }
                let response =
                    core.time_warp_beat_to_sample_json(target_beat, target_sample);
                let value: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or_default();
                if value["ok"].as_bool() == Some(true) {
                    let bpm = value["bpm"].as_f64().unwrap_or(f64::from(warp_tempo.get()));
                    let mapped = value["mapped_sample"].as_u64().unwrap_or(target_sample);
                    warp_tempo.set(bpm as f32);
                    warp_status.set(format!(
                        "TIME WARP: BAR @ {target_beat:.2} → SAMPLE {mapped} · {bpm:.1} BPM"
                    ));
                } else {
                    let code = value["code"].as_str().unwrap_or("time_warp_failed");
                    warp_status.set(format!("TIME WARP FAILED: {code}"));
                }
            });
        let mut card_children: Vec<View> = vec![
            View::HStack(vec![
                icon("meter"),
                View::Text("TEMPO".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
                View::Spacer,
                self.window_detach_button("tempo-map", "DETACH"),
                View::Caption(format!("{:.1} BPM", self.tempo.get())),
            ]),
            // The tempo map itself: nodes, ramp/step segments and the
            // playhead, directly editable like the transport's other
            // curves.
            View::canvas("tempo_graph").frame(None, Some(132)),
            View::grid(
                2,
                8,
                vec![
                    tempo_down.into(),
                    tempo_up.into(),
                    tempo_tap.into(),
                    tempo_detect.into(),
                ],
            ),
            View::HStack(vec![
                View::Caption(format!("TS {sig_num}/{sig_den}")),
                sig_num_down.into(),
                sig_num_up.into(),
                sig_den_button.into(),
                sig_del_button.into(),
            ]),
        ];
        card_children.extend([
            View::HStack(vec![
                View::Caption(format!(
                    "KEY {} {} SIG {}",
                    KEY_ROOT_NAMES[key_root as usize],
                    KEY_SCALE_NAMES[key_scale as usize],
                    key_signature_label(key_root, key_scale)
                )),
                key_root_button.into(),
                key_scale_button.into(),
                key_detect_button.into(),
            ]),
            View::grid(
                5,
                8,
                vec![
                    event_prev.into(),
                    event_next.into(),
                    event_beat_down,
                    event_beat_up,
                    View::Spacer,
                ],
            ),
            View::Caption(event_summary),
            View::grid(
                3,
                8,
                vec![event_ramp.into(), event_add.into(), event_del_button.into()],
            ),
            View::HStack(vec![
                View::Caption("TIME WARP".to_owned()),
                time_warp_button.into(),
            ]),
        ]);
        // Signature strip (one row per signature event) goes LAST:
        // the engine's signature count can change between frames as
        // polls land, and trailing rows cannot shift the retained
        // layout paths of the controls above them.
        card_children.extend(signature_rows);
        let tempo_card = View::Card(vec![View::VStack(card_children)]);

        tempo_card
    }
}
