

impl HirariAmeApp {

    pub(crate) fn sampler_card_view(&self) -> View {

        let state_json = self
            .core
            .as_ref()
            .map(|core| core.sampler_state_json())
            .unwrap_or_default();
        let parsed: serde_json::Value =
            serde_json::from_str(&state_json).unwrap_or(serde_json::Value::Null);
        let loaded = parsed["loaded"].as_bool().unwrap_or(false);
        let layers = parsed["layers"].as_array().cloned().unwrap_or_default();
        let layer_a_loaded = layers
            .first()
            .and_then(|layer| layer["loaded"].as_bool())
            .unwrap_or(false);
        let layer_b_loaded = layers
            .get(1)
            .and_then(|layer| layer["loaded"].as_bool())
            .unwrap_or(false);
        let layer_b_name = layers
            .get(1)
            .and_then(|layer| layer["name"].as_str())
            .unwrap_or("")
            .to_owned();
        let layer_b_frames = layers
            .get(1)
            .and_then(|layer| layer["frames"].as_u64())
            .unwrap_or(0);
        let layer_b_root = layers
            .get(1)
            .and_then(|layer| layer["root_name"].as_str())
            .unwrap_or("C4")
            .to_owned();
        let velocity = parsed["velocity"].as_u64().unwrap_or(100).clamp(1, 127) as u8;
        let velocity_norm = sampler_velocity_norm(f32::from(velocity));
        let layer_a_velocity_low = layers
            .first()
            .and_then(|layer| layer["velocity_low"].as_u64())
            .unwrap_or(0);
        let layer_a_velocity_high = layers
            .first()
            .and_then(|layer| layer["velocity_high"].as_u64())
            .unwrap_or(127);
        let layer_b_velocity_low = layers
            .get(1)
            .and_then(|layer| layer["velocity_low"].as_u64())
            .unwrap_or(0);
        let layer_b_velocity_high = layers
            .get(1)
            .and_then(|layer| layer["velocity_high"].as_u64())
            .unwrap_or(127);
        let velocity_split_on = layer_a_velocity_low == 1
            && layer_a_velocity_high == 64
            && layer_b_velocity_low == 65
            && layer_b_velocity_high == 127;
        let layer_a_key_low = layers
            .first()
            .and_then(|layer| layer["key_low"].as_u64())
            .unwrap_or(0);
        let layer_a_key_high = layers
            .first()
            .and_then(|layer| layer["key_high"].as_u64())
            .unwrap_or(127);
        let layer_b_key_low = layers
            .get(1)
            .and_then(|layer| layer["key_low"].as_u64())
            .unwrap_or(0);
        let layer_b_key_high = layers
            .get(1)
            .and_then(|layer| layer["key_high"].as_u64())
            .unwrap_or(127);
        let key_split_on = layer_a_key_low == 0
            && layer_a_key_high == 59
            && layer_b_key_low == 60
            && layer_b_key_high == 127;
        let gain_db = parsed["gain_db"].as_f64().unwrap_or(0.0) as f32;
        let gain_norm = sampler_gain_norm(gain_db);
        let tune_cents = parsed["tune_cents"].as_f64().unwrap_or(0.0) as f32;
        let tune_norm = sampler_tune_norm(tune_cents);
        let round_robin_on = parsed["round_robin"].as_bool().unwrap_or(false);
        let root_pitch = parsed["root_pitch"].as_u64().unwrap_or(60).min(127) as u8;
        let root_name = parsed["root_name"].as_str().unwrap_or("C4").to_owned();
        let sample_name = parsed["name"].as_str().unwrap_or("").to_owned();
        let frames = parsed["frames"].as_u64().unwrap_or(0);
        let loop_enabled = parsed["loop"].as_bool().unwrap_or(false);
        let filter_mode = self.sampler_filter_mode.get().min(3);
        let filter_label = SAMPLER_FILTER_MODES[filter_mode as usize];
        let cutoff_norm = self.sampler_cutoff.get().clamp(0.0, 1.0);
        let cutoff_hz = sampler_filter_cutoff_hz(cutoff_norm);
        let resonance = self.sampler_resonance.get().clamp(0.0, 1.0);
        let sample_start = self.sampler_start.get().clamp(0.0, 1.0);
        let sample_end = self.sampler_end.get().clamp(0.0, 1.0);
        let sample_reverse = self.sampler_reverse.get();

        let load_core = self.core.clone();
        let load_clip = self.selected_clip.clone();
        let load_status = self.sampler_status.clone();
        let load_button = ButtonView::new("LOAD REGION")
            .action_id("sampler.load_region")
            .secondary()
            .tooltip("Load the selected audio region into the sampler and detect its root pitch")
            .on_press(move |_| {
                let Some(core) = &load_core else {
                    load_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let Some((track_id, clip_id)) = load_clip.get() else {
                    load_status.set("SAMPLER: NO REGION".to_owned());
                    return;
                };
                if clip_id <= 0 {
                    load_status.set("SAMPLER: NO REGION".to_owned());
                    return;
                }
                let response = core.sampler_load_region_json(track_id, clip_id as u32);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    load_status.set(format!(
                        "SAMPLER LOADED: {} {} FRAMES ROOT {}",
                        parsed["name"].as_str().unwrap_or("Region"),
                        parsed["frames"].as_u64().unwrap_or(0),
                        parsed["root_name"].as_str().unwrap_or("C4"),
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    load_status.set(format!("SAMPLER: {code}"));
                }
            });

        let load_b_core = self.core.clone();
        let load_b_clip = self.selected_clip.clone();
        let load_b_status = self.sampler_status.clone();
        let load_b_button = ButtonView::new("LOAD B")
            .action_id("sampler.load_layer_b")
            .secondary()
            .tooltip("Load the selected audio region into sampler layer B")
            .on_press(move |_| {
                let Some(core) = &load_b_core else {
                    load_b_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let Some((track_id, clip_id)) = load_b_clip.get() else {
                    load_b_status.set("SAMPLER: NO REGION".to_owned());
                    return;
                };
                if clip_id <= 0 {
                    load_b_status.set("SAMPLER: NO REGION".to_owned());
                    return;
                }
                let response = core.sampler_load_layer_json(1, track_id, clip_id as u32);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    load_b_status.set(format!(
                        "SAMPLER LAYER B LOADED: {} {} FRAMES ROOT {}",
                        parsed["name"].as_str().unwrap_or("Region"),
                        parsed["frames"].as_u64().unwrap_or(0),
                        parsed["root_name"].as_str().unwrap_or("C4"),
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    load_b_status.set(format!("SAMPLER: {code}"));
                }
            });

        let round_robin_core = self.core.clone();
        let round_robin_status = self.sampler_status.clone();
        let round_robin_state = self.sampler_round_robin.clone();
        let round_robin_button = ButtonView::new(if round_robin_on {
            "ROUND ROBIN ON"
        } else {
            "ROUND ROBIN OFF"
        })
        .action_id("sampler.round_robin_toggle")
        .secondary()
        .tooltip("Alternate triggers between sampler layers A and B")
        .on_press(move |_| {
            let Some(core) = &round_robin_core else {
                round_robin_status.set("SAMPLER UNAVAILABLE".to_owned());
                return;
            };
            let response = core.sampler_set_round_robin_json(!round_robin_on);
            let parsed: serde_json::Value =
                serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
            if parsed["ok"].as_bool().unwrap_or(false) {
                let on = parsed["round_robin"].as_bool().unwrap_or(false);
                round_robin_state.set(on);
                round_robin_status.set(format!(
                    "SAMPLER ROUND ROBIN {}",
                    if on { "ON" } else { "OFF" }
                ));
            } else {
                let code = parsed["code"]
                    .as_str()
                    .unwrap_or("failed")
                    .to_ascii_uppercase();
                round_robin_status.set(format!("SAMPLER: {code}"));
            }
        });

        let clear_core = self.core.clone();
        let clear_status = self.sampler_status.clone();
        let clear_mode = self.sampler_filter_mode.clone();
        let clear_cutoff = self.sampler_cutoff.clone();
        let clear_resonance = self.sampler_resonance.clone();
        let clear_start = self.sampler_start.clone();
        let clear_end = self.sampler_end.clone();
        let clear_reverse = self.sampler_reverse.clone();
        let clear_round_robin = self.sampler_round_robin.clone();
        let clear_velocity = self.sampler_velocity.clone();
        let clear_velocity_split = self.sampler_velocity_split.clone();
        let clear_key_split = self.sampler_key_split.clone();
        let clear_gain = self.sampler_gain.clone();
        let clear_tune = self.sampler_tune.clone();
        let clear_button = ButtonView::new("CLEAR")
            .action_id("sampler.clear")
            .secondary()
            .tooltip("Unload the sampler sample")
            .on_press(move |_| {
                let Some(core) = &clear_core else {
                    clear_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let response = core.sampler_clear_json();
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    clear_mode.set(0);
                    clear_cutoff.set(1.0);
                    clear_resonance.set(0.0);
                    clear_start.set(0.0);
                    clear_end.set(1.0);
                    clear_reverse.set(false);
                    clear_round_robin.set(false);
                    clear_velocity.set(100.0);
                    clear_velocity_split.set(false);
                    clear_key_split.set(false);
                    clear_gain.set(0.0);
                    clear_tune.set(0.0);
                    clear_status.set("SAMPLER CLEARED".to_owned());
                } else {
                    clear_status.set("SAMPLER CLEAR FAILED".to_owned());
                }
            });

        let root_down_core = self.core.clone();
        let root_down_status = self.sampler_status.clone();
        let root_down = ButtonView::new("ROOT -1")
            .action_id("sampler.root_down")
            .secondary()
            .tooltip("Lower the sampler root note by one semitone")
            .on_press(move |_| {
                let Some(core) = &root_down_core else {
                    root_down_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let response = core.sampler_set_root_json(root_pitch.saturating_sub(1));
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    root_down_status.set(format!(
                        "SAMPLER ROOT {}",
                        parsed["root_name"].as_str().unwrap_or("C4")
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    root_down_status.set(format!("SAMPLER: {code}"));
                }
            });
        let root_up_core = self.core.clone();
        let root_up_status = self.sampler_status.clone();
        let root_up = ButtonView::new("ROOT +1")
            .action_id("sampler.root_up")
            .secondary()
            .tooltip("Raise the sampler root note by one semitone")
            .on_press(move |_| {
                let Some(core) = &root_up_core else {
                    root_up_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let response = core.sampler_set_root_json(root_pitch.saturating_add(1).min(127));
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    root_up_status.set(format!(
                        "SAMPLER ROOT {}",
                        parsed["root_name"].as_str().unwrap_or("C4")
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    root_up_status.set(format!("SAMPLER: {code}"));
                }
            });
        let loop_core = self.core.clone();
        let loop_status = self.sampler_status.clone();
        let loop_button = ButtonView::new(if loop_enabled { "LOOP ON" } else { "LOOP OFF" })
            .action_id("sampler.loop_toggle")
            .secondary()
            .tooltip("Toggle looping of the triggered sampler sample")
            .on_press(move |_| {
                let Some(core) = &loop_core else {
                    loop_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let response = core.sampler_set_loop_json(!loop_enabled);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    let on = parsed["loop"].as_bool().unwrap_or(false);
                    loop_status.set(format!("SAMPLER LOOP {}", if on { "ON" } else { "OFF" }));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    loop_status.set(format!("SAMPLER: {code}"));
                }
            });
        let env_core = self.core.clone();
        let env_state = self.sampler_env_preset.clone();
        let env_status = self.sampler_status.clone();
        let env_label = SAMPLER_ENVELOPE_PRESETS[(self.sampler_env_preset.get().min(2)) as usize].0;
        let env_button = ButtonView::new(format!("ENV {env_label}"))
            .action_id("sampler.env_preset")
            .secondary()
            .tooltip("Cycle the sampler amp envelope: RAW, PLUCK, PAD")
            .on_press(move |_| {
                let next = (env_state.get() + 1) % 3;
                let Some(core) = &env_core else {
                    env_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let (label, attack, decay, sustain, release) =
                    SAMPLER_ENVELOPE_PRESETS[next as usize];
                let response = core.sampler_set_envelope_json(attack, decay, sustain, release);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    env_state.set(next);
                    env_status.set(format!("SAMPLER ENV {label}"));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    env_status.set(format!("SAMPLER: {code}"));
                }
            });

        let filter_core = self.core.clone();
        let filter_state = self.sampler_filter_mode.clone();
        let filter_cutoff_state = self.sampler_cutoff.clone();
        let filter_res_state = self.sampler_resonance.clone();
        let filter_status = self.sampler_status.clone();
        let filter_button = ButtonView::new(format!("FILTER {filter_label}"))
            .action_id("sampler.filter_mode")
            .secondary()
            .tooltip("Cycle the sampler filter: OFF, LP, HP, BP")
            .on_press(move |_| {
                let next = (filter_state.get().min(3) + 1) % 4;
                let Some(core) = &filter_core else {
                    filter_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let response = core.sampler_set_filter_json(
                    next,
                    sampler_filter_cutoff_hz(filter_cutoff_state.get()),
                    filter_res_state.get().clamp(0.0, 1.0),
                );
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    filter_state.set(next);
                    filter_status.set(format!(
                        "SAMPLER FILTER {}",
                        SAMPLER_FILTER_MODES[next as usize]
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    filter_status.set(format!("SAMPLER: {code}"));
                }
            });
        let cutoff_core = self.core.clone();
        let cutoff_state = self.sampler_cutoff.clone();
        let cutoff_mode = self.sampler_filter_mode.clone();
        let cutoff_res = self.sampler_resonance.clone();
        let cutoff_status = self.sampler_status.clone();
        let cutoff_slider = SliderView::new(cutoff_norm, 0.0, 1.0)
            .action_id("sampler.cutoff")
            .on_change(move |value| {
                let norm = value.clamp(0.0, 1.0);
                let hz = sampler_filter_cutoff_hz(norm);
                let Some(core) = &cutoff_core else {
                    return;
                };
                let response = core.sampler_set_filter_json(
                    cutoff_mode.get().min(3),
                    hz,
                    cutoff_res.get().clamp(0.0, 1.0),
                );
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    cutoff_state.set(norm);
                    cutoff_status.set(format!(
                        "SAMPLER CUTOFF {}",
                        sampler_filter_cutoff_label(hz)
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    cutoff_status.set(format!("SAMPLER: {code}"));
                }
            });
        let resonance_core = self.core.clone();
        let resonance_state = self.sampler_resonance.clone();
        let resonance_mode = self.sampler_filter_mode.clone();
        let resonance_cutoff = self.sampler_cutoff.clone();
        let resonance_status = self.sampler_status.clone();
        let resonance_slider = SliderView::new(resonance, 0.0, 1.0)
            .action_id("sampler.resonance")
            .on_change(move |value| {
                let res = value.clamp(0.0, 1.0);
                let Some(core) = &resonance_core else {
                    return;
                };
                let response = core.sampler_set_filter_json(
                    resonance_mode.get().min(3),
                    sampler_filter_cutoff_hz(resonance_cutoff.get()),
                    res,
                );
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    resonance_state.set(res);
                    resonance_status.set(format!("SAMPLER RESONANCE {:.0}%", res * 100.0));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    resonance_status.set(format!("SAMPLER: {code}"));
                }
            });

        let start_core = self.core.clone();
        let start_state = self.sampler_start.clone();
        let start_end_state = self.sampler_end.clone();
        let start_reverse_state = self.sampler_reverse.clone();
        let start_status = self.sampler_status.clone();
        let start_slider = SliderView::new(sample_start, 0.0, 1.0)
            .action_id("sampler.sample_start")
            .on_change(move |value| {
                let Some(core) = &start_core else {
                    return;
                };
                let end = start_end_state.get().clamp(0.0, 1.0);
                let start = value.clamp(0.0, (end - 0.01).max(0.0));
                let _ = apply_sampler_bounds(
                    core,
                    &start_state,
                    &start_end_state,
                    &start_reverse_state,
                    &start_status,
                    start,
                    end,
                    start_reverse_state.get(),
                );
            });
        let end_core = self.core.clone();
        let end_start_state = self.sampler_start.clone();
        let end_state = self.sampler_end.clone();
        let end_reverse_state = self.sampler_reverse.clone();
        let end_status = self.sampler_status.clone();
        let end_slider = SliderView::new(sample_end, 0.0, 1.0)
            .action_id("sampler.sample_end")
            .on_change(move |value| {
                let Some(core) = &end_core else {
                    return;
                };
                let start = end_start_state.get().clamp(0.0, 1.0);
                let end = value.clamp((start + 0.01).min(1.0), 1.0);
                let _ = apply_sampler_bounds(
                    core,
                    &end_start_state,
                    &end_state,
                    &end_reverse_state,
                    &end_status,
                    start,
                    end,
                    end_reverse_state.get(),
                );
            });
        let reverse_core = self.core.clone();
        let reverse_start_state = self.sampler_start.clone();
        let reverse_end_state = self.sampler_end.clone();
        let reverse_state = self.sampler_reverse.clone();
        let reverse_status = self.sampler_status.clone();
        let reverse_button = ButtonView::new(if sample_reverse {
            "REVERSE ON"
        } else {
            "REVERSE OFF"
        })
        .action_id("sampler.reverse_toggle")
        .secondary()
        .tooltip("Toggle reverse playback of the trimmed sampler range")
        .on_press(move |_| {
            let Some(core) = &reverse_core else {
                reverse_status.set("SAMPLER UNAVAILABLE".to_owned());
                return;
            };
            let next = !reverse_state.get();
            let _ = apply_sampler_bounds(
                core,
                &reverse_start_state,
                &reverse_end_state,
                &reverse_state,
                &reverse_status,
                reverse_start_state.get().clamp(0.0, 1.0),
                reverse_end_state.get().clamp(0.0, 1.0),
                next,
            );
        });

        let velocity_core = self.core.clone();
        let velocity_state = self.sampler_velocity.clone();
        let velocity_status = self.sampler_status.clone();
        let velocity_slider = SliderView::new(velocity_norm, 0.0, 1.0)
            .action_id("sampler.velocity")
            .on_change(move |value| {
                let vel = sampler_velocity_u8(value);
                let Some(core) = &velocity_core else {
                    return;
                };
                let response = core.sampler_set_velocity_json(vel);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    velocity_state.set(f32::from(vel));
                    velocity_status.set(format!("SAMPLER VELOCITY {vel}"));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    velocity_status.set(format!("SAMPLER: {code}"));
                }
            });
        let velocity_split_core = self.core.clone();
        let velocity_split_status = self.sampler_status.clone();
        let velocity_split_state = self.sampler_velocity_split.clone();
        let velocity_split_button = ButtonView::new(if velocity_split_on {
            "VEL SPLIT ON"
        } else {
            "VEL SPLIT OFF"
        })
        .action_id("sampler.velocity_split_toggle")
        .secondary()
        .tooltip("Split sampler layers by pad velocity (A 1-64, B 65-127)")
        .on_press(move |_| {
            let Some(core) = &velocity_split_core else {
                velocity_split_status.set("SAMPLER UNAVAILABLE".to_owned());
                return;
            };
            let next = !velocity_split_on;
            let (a, b) = if next {
                ((1u32, 64u32), (65u32, 127u32))
            } else {
                ((0u32, 127u32), (0u32, 127u32))
            };
            let first: serde_json::Value =
                serde_json::from_str(&core.sampler_set_layer_velocity_json(0, a.0, a.1))
                    .unwrap_or(serde_json::Value::Null);
            if !first["ok"].as_bool().unwrap_or(false) {
                let code = first["code"]
                    .as_str()
                    .unwrap_or("failed")
                    .to_ascii_uppercase();
                velocity_split_status.set(format!("SAMPLER: {code}"));
                return;
            }
            let second: serde_json::Value =
                serde_json::from_str(&core.sampler_set_layer_velocity_json(1, b.0, b.1))
                    .unwrap_or(serde_json::Value::Null);
            if second["ok"].as_bool().unwrap_or(false) {
                velocity_split_state.set(next);
                velocity_split_status.set(format!(
                    "SAMPLER VEL SPLIT {}",
                    if next { "ON" } else { "OFF" }
                ));
            } else {
                let code = second["code"]
                    .as_str()
                    .unwrap_or("failed")
                    .to_ascii_uppercase();
                velocity_split_status.set(format!("SAMPLER: {code}"));
            }
        });

        let key_split_core = self.core.clone();
        let key_split_status = self.sampler_status.clone();
        let key_split_state = self.sampler_key_split.clone();
        let key_split_button = ButtonView::new(if key_split_on {
            "KEY SPLIT ON"
        } else {
            "KEY SPLIT OFF"
        })
        .action_id("sampler.key_split_toggle")
        .secondary()
        .tooltip("Split sampler layers by key (A C-1-B3, B C4-G9)")
        .on_press(move |_| {
            let Some(core) = &key_split_core else {
                key_split_status.set("SAMPLER UNAVAILABLE".to_owned());
                return;
            };
            let next = !key_split_on;
            let (a, b) = if next {
                ((0u32, 59u32), (60u32, 127u32))
            } else {
                ((0u32, 127u32), (0u32, 127u32))
            };
            let first: serde_json::Value =
                serde_json::from_str(&core.sampler_set_layer_key_json(0, a.0, a.1))
                    .unwrap_or(serde_json::Value::Null);
            if !first["ok"].as_bool().unwrap_or(false) {
                let code = first["code"]
                    .as_str()
                    .unwrap_or("failed")
                    .to_ascii_uppercase();
                key_split_status.set(format!("SAMPLER: {code}"));
                return;
            }
            let second: serde_json::Value =
                serde_json::from_str(&core.sampler_set_layer_key_json(1, b.0, b.1))
                    .unwrap_or(serde_json::Value::Null);
            if second["ok"].as_bool().unwrap_or(false) {
                key_split_state.set(next);
                key_split_status.set(format!(
                    "SAMPLER KEY SPLIT {}",
                    if next { "ON" } else { "OFF" }
                ));
            } else {
                let code = second["code"]
                    .as_str()
                    .unwrap_or("failed")
                    .to_ascii_uppercase();
                key_split_status.set(format!("SAMPLER: {code}"));
            }
        });

        let gain_core = self.core.clone();
        let gain_state = self.sampler_gain.clone();
        let gain_status = self.sampler_status.clone();
        let gain_slider = SliderView::new(gain_norm, 0.0, 1.0)
            .action_id("sampler.gain")
            .on_change(move |value| {
                let db = sampler_gain_db(value);
                let Some(core) = &gain_core else {
                    return;
                };
                let response = core.sampler_set_gain_json(db);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    gain_state.set(db);
                    gain_status.set(format!("SAMPLER GAIN {:+.1} dB", db));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    gain_status.set(format!("SAMPLER: {code}"));
                }
            });
        let tune_core = self.core.clone();
        let tune_state = self.sampler_tune.clone();
        let tune_status = self.sampler_status.clone();
        let tune_slider = SliderView::new(tune_norm, 0.0, 1.0)
            .action_id("sampler.tune")
            .on_change(move |value| {
                let cents = sampler_tune_cents(value);
                let Some(core) = &tune_core else {
                    return;
                };
                let response = core.sampler_set_tune_json(cents);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    tune_state.set(cents);
                    tune_status.set(format!("SAMPLER TUNE {}", sampler_tune_label(cents)));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    tune_status.set(format!("SAMPLER: {code}"));
                }
            });

        let mut rows = vec![View::HStack(vec![
            icon("synth"),
            View::Text("SAMPLER".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
        ])];
    include!("sampler_card_sample_rows.rs")
    }

}
