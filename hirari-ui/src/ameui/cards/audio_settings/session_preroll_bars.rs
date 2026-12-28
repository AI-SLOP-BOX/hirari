

impl HirariAmeApp {
    /// Session pre-roll length in bars (see `preroll_bars_value`):
    /// the transport record starts read this, the settings selector
    /// paints it, and the selector writes it through
    /// `set_session_preroll_bars` after persisting.
    pub(in crate::ameui) fn session_preroll_bars(&self) -> u32 {
        preroll_bars_value()
    }

    /// Sets the session pre-roll length (clamped to 0..=4). Paired with
    /// a successful `save_preroll_bars` persist by the selector; tests
    /// set it directly to pin record starts deterministically.
    pub(in crate::ameui) fn set_session_preroll_bars(&self, bars: u32) {
        set_preroll_bars_value(bars);
    }

    pub(crate) fn audio_settings_view(&self) -> View {
        let sample_rate = self.sample_rate.get();
        // Audio settings (the audio settings parity): sample-rate and
        // buffer cyclers plus reconnect, read from the engine each poll.
        let audio_ready = self.audio_ready.get();
        let audio_devices = self.device_count.get();
        let audio_buffer = self.audio_buffer.get();
        let rate_core = self.core.clone();
        let rate_state = self.audio_buffer.clone();
        let rate_sample_rate = self.sample_rate.clone();
        let rate_status = self.status.clone();
        let rate_precount = self.precount_bars.clone();
        let jack_manages_device = cfg!(target_os = "linux") && audio_ready;
        let rate_button = ButtonView::new(format!("{:.1} kHz", sample_rate / 1000.0))
            .action_id("audio.sample_rate_cycle")
            .tooltip(if jack_manages_device {
                "Project rate follows the loaded session. JACK controls the device rate."
            } else {
                "Cycle the sample rate"
            })
            .secondary()
            .disabled(jack_manages_device)
            .on_press(move |_| {
                const RATES: [u32; 5] = [44_100, 48_000, 88_200, 96_000, 192_000];
                let Some(core) = &rate_core else { return };
                let current = rate_sample_rate.get() as u32;
                let next = RATES
                    .iter()
                    .copied()
                    .find(|rate| *rate > current)
                    .unwrap_or(RATES[0]);
                if core.apply_audio_config(next, rate_state.get()) {
                    rate_status.set(format!("AUDIO {} Hz", next));
                    let device_uid = crate::settings::load_audio()
                        .map(|stored| stored.device_uid)
                        .unwrap_or_default();
                    crate::settings::save_audio(&crate::settings::AudioSettings {
                        sample_rate: next,
                        buffer_size: rate_state.get(),
                        device_uid,
                        low_latency_mode: crate::settings::load_audio()
                            .is_some_and(|stored| stored.low_latency_mode),
                        precount_bars: preserved_precount_bars(&rate_precount),
                        preroll_bars: preserved_preroll_bars(),
                    });
                } else {
                    rate_status.set("AUDIO CONFIG FAILED".to_owned());
                }
            });
        let buffer_core = self.core.clone();
        let buffer_state = self.audio_buffer.clone();
        let buffer_sample_rate = self.sample_rate.clone();
        let buffer_status = self.status.clone();
        let buffer_precount = self.precount_bars.clone();
        let buffer_feedback = self.transport_feedback.clone();
        let buffer_button = ButtonView::new(format!("{audio_buffer} spl"))
            .action_id("audio.buffer_cycle")
            .secondary()
            .on_press(move |_| {
                const SIZES: [u32; 7] = [32, 64, 128, 256, 512, 1024, 2048];
                let Some(core) = &buffer_core else { return };
                let next = SIZES
                    .iter()
                    .copied()
                    .find(|size| *size > buffer_state.get())
                    .unwrap_or(SIZES[0]);
                let rate = buffer_sample_rate.get().max(1.0) as u32;
                if core.apply_audio_config(rate, next) {
                    buffer_state.set(next);
                    buffer_status.set(format!("AUDIO BUFFER {}", next));
                    let device_uid = crate::settings::load_audio()
                        .map(|stored| stored.device_uid)
                        .unwrap_or_default();
                    crate::settings::save_audio(&crate::settings::AudioSettings {
                        sample_rate: rate,
                        buffer_size: next,
                        device_uid,
                        low_latency_mode: crate::settings::load_audio()
                            .is_some_and(|stored| stored.low_latency_mode),
                        precount_bars: preserved_precount_bars(&buffer_precount),
                        preroll_bars: preserved_preroll_bars(),
                    });
                } else {
                    buffer_status.set("AUDIO CONFIG FAILED".to_owned());
                    buffer_feedback.set(Some("Audio buffer could not be changed".to_owned()));
                }
            });
        let reconnect_core = self.core.clone();
        let reconnect_status = self.status.clone();
        let reconnect_button = ButtonView::new("RECONNECT")
            .content(View::Text("RECONNECT".to_owned()).font_size(11))
            .action_id("audio.reconnect")
            .secondary()
            .on_press(move |_| {
                if let Some(core) = &reconnect_core {
                    core.try_reconnect_audio_device();
                    reconnect_status.set(if core.is_audio_device_ready() {
                        "DEVICE RECONNECTED".to_owned()
                    } else {
                        "DEVICE RECONNECT FAILED".to_owned()
                    });
                }
            });
        // Device cycle + select (on_select_device): the cycle picks
        // a pending index, USE applies it at the current config values.
        let device_list = self.audio_devices.get();
        let pending_index = self
            .device_index
            .get()
            .min(device_list.len().saturating_sub(1) as u32);
        let device_name = device_list
            .get(pending_index as usize)
            .map(|device| device.name.clone())
            .unwrap_or_else(|| "no device".to_owned());
        let cycle_state = self.device_index.clone();
        let device_count_for_cycle = device_list.len() as u32;
        let device_button = ButtonView::new(format!("DEVICE: {device_name}"))
            .action_id("audio.device_cycle")
            .secondary()
            .on_press(move |_| {
                if device_count_for_cycle > 0 {
                    cycle_state.set((cycle_state.get() + 1) % device_count_for_cycle);
                }
            });
        let use_core = self.core.clone();
        let use_devices = self.audio_devices.clone();
        let use_index = self.device_index.clone();
        let use_buffer = self.audio_buffer.clone();
        let use_sample_rate = self.sample_rate.clone();
        let use_status = self.status.clone();
        let use_precount = self.precount_bars.clone();
        let use_button = ButtonView::new("USE")
            .action_id("audio.device_select")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &use_core else { return };
                let devices = use_devices.get();
                let index = use_index.get().min(devices.len().saturating_sub(1) as u32) as usize;
                let Some(device) = devices.get(index) else {
                    return;
                };
                let sample_rate = match use_sample_rate.get().round() as u32 {
                    44_100 | 48_000 | 88_200 | 96_000 | 192_000 => {
                        use_sample_rate.get().round() as u32
                    }
                    _ => 48_000,
                };
                let buffer_size = match use_buffer.get() {
                    32 | 64 | 128 | 256 | 512 | 1024 | 2048 => use_buffer.get(),
                    _ => 256,
                };
                if core.select_audio_device(device.id, sample_rate, buffer_size) {
                    use_status.set(format!("AUDIO DEVICE SELECTED: {}", device.name));
                    crate::settings::save_audio(&crate::settings::AudioSettings {
                        sample_rate,
                        buffer_size,
                        device_uid: device.uid.clone(),
                        low_latency_mode: crate::settings::load_audio()
                            .is_some_and(|stored| stored.low_latency_mode),
                        precount_bars: preserved_precount_bars(&use_precount),
                        preroll_bars: preserved_preroll_bars(),
                    });
                } else {
                    use_status.set("DEVICE SELECTION FAILED".to_owned());
                }
            });
        let device_rate = self.device_sample_rate.get();
        let io_rate = if device_rate > 0.0 && (device_rate - sample_rate).abs() >= 1.0 {
            format!(" · {:.1} kHz I/O", device_rate / 1000.0)
        } else {
            String::new()
        };
        // Metronome count-in (pre-count) length for record starts.
        let precount_state = self.precount_bars.clone();
        let bars = self.precount_bars.get().min(4);
        let mut precount_options = vec![SelectOption::new("0", "No count-in")];
        for value in 1..=4u32 {
            precount_options.push(SelectOption::new(
                value.to_string(),
                format!("{value} bar{} click", if value == 1 { "" } else { "s" }),
            ));
        }
        let precount_selector = SelectView::new(bars.to_string(), precount_options)
            .action_id("audio.precount")
            .on_change(move |value| {
                let bars = value.parse::<u32>().unwrap_or(1).clamp(0, 4);
                precount_state.set(bars);
                // Persist alongside the other audio preferences so the
                // choice survives a restart (the transport adopts the
                // stored value at record start).
                crate::settings::save_precount_bars(bars);
            });
        // The selector is offered unconditionally, but clicks only
        // sound with the metronome on: say so when a count-in is armed
        // with the click off (the record start auto-enables it and
        // names it in the transport feedback).
        let click_auto_enable_note = bars > 0 && !self.metronome_enabled.get();

        // Transport pre-roll length for record starts: playback rolls
        // this many bars before the punch-in / record position while
        // capture stays disarmed until that anchor (the count-in, when
        // armed, clicks before the pre-roll span). Persist-first like
        // the undo-depth cycler below: the preference store runs first
        // and the session copy moves only on a successful store, so a
        // failed write leaves the painted/recorded value untouched.
        let preroll_bars_now = self.session_preroll_bars();
        let mut preroll_options = vec![SelectOption::new("0", "No pre-roll")];
        for value in 1..=4u32 {
            preroll_options.push(SelectOption::new(
                value.to_string(),
                format!("{value} bar{} roll", if value == 1 { "" } else { "s" }),
            ));
        }
        let preroll_feedback = self.transport_feedback.clone();
        let preroll_selector = SelectView::new(preroll_bars_now.to_string(), preroll_options)
            .action_id("audio.preroll")
            .on_change(move |value| {
                let bars = value.parse::<u32>().unwrap_or(0).clamp(0, 4);
                match crate::settings::save_preroll_bars(bars) {
                    true => set_preroll_bars_value(bars),
                    false => preroll_feedback.set(Some("Pre-roll could not be saved".to_owned())),
                }
            });

        let low_latency_core = self.core.clone();
        let low_latency_state = self.low_latency_mode.clone();
        let low_latency_sample_rate = self.sample_rate.clone();
        let low_latency_buffer = self.audio_buffer.clone();
        let low_latency_precount = self.precount_bars.clone();
        let low_latency_on = self.low_latency_mode.get();
        let low_latency_button = ButtonView::new("LOW LATENCY")
            .action_id("audio.low_latency_toggle")
            .tooltip("Constrain plugin delay compensation for lower monitoring latency")
            .on_press(move |_| {
                let Some(core) = &low_latency_core else {
                    return;
                };
                let next = !low_latency_state.get();
                if core.set_low_latency_mode(next) {
                    low_latency_state.set(core.low_latency_mode());
                    let sample_rate = match low_latency_sample_rate.get().round() as u32 {
                        44_100 | 48_000 | 88_200 | 96_000 | 192_000 => {
                            low_latency_sample_rate.get().round() as u32
                        }
                        _ => 48_000,
                    };
                    let buffer_size = match low_latency_buffer.get() {
                        32 | 64 | 128 | 256 | 512 | 1024 | 2048 => low_latency_buffer.get(),
                        _ => 256,
                    };
                    let device_uid = crate::settings::load_audio()
                        .map(|stored| stored.device_uid)
                        .unwrap_or_default();
                    crate::settings::save_audio(&crate::settings::AudioSettings {
                        sample_rate,
                        buffer_size,
                        device_uid,
                        low_latency_mode: next,
                        precount_bars: preserved_precount_bars(&low_latency_precount),
                        preroll_bars: preserved_preroll_bars(),
                    });
                }
            });
        let low_latency_button = if low_latency_on {
            low_latency_button.primary()
        } else {
            low_latency_button.secondary()
        };

        // External sync setup: protocol/source cyclers, the enable
        // toggle, and the project-FPS cycler, applied through the
        // prefs-aware configure route with the persisted sync
        // settings (and persisted on acceptance, restored at
        // startup). All labels mirror engine state each poll, so a
        // rejected combination (e.g. enabled Internal + MTC) never
        // sticks. An off-table stored source paints its raw label
        // from the readout (see `ext_sync_source_paint_label`), and
        // presses that only change other fields rebuild their
        // candidate from the engine re-read (`ext_sync_press_base`),
        // so it is never clobbered by the stale painted index.
        let sync_protocol_index = self.ext_sync_protocol.get().min(2) as usize;
        // Paint truth: the readout's raw source segment wins over the
        // cycler index for off-table sources (the index state keeps
        // its previous value there), so a stored `MidiPort(99)`
        // paints `SRC: MIDI 99`, never the stale table label.
        let sync_source_label = HirariAmeApp::ext_sync_source_paint_label(
            &self.ext_sync_readout.get(),
            &self.ext_sync_midi_endpoints.get(),
        );
        let sync_enabled_now = self.ext_sync_enabled.get();
        let sync_endpoints = self.ext_sync_midi_endpoints.clone();
        let sync_proto_core = self.core.clone();
        let sync_proto_state = self.ext_sync_protocol.clone();
        let sync_proto_source = self.ext_sync_source.clone();
        let sync_proto_enabled = self.ext_sync_enabled.clone();
        let sync_proto_status = self.status.clone();
        let sync_proto_feedback = self.transport_feedback.clone();
        let sync_proto_endpoints = sync_endpoints.clone();
        let sync_protocol_button = ButtonView::new(format!(
            "SYNC: {}",
            EXT_SYNC_PROTOCOLS[sync_protocol_index].1
        ))
        .action_id("audio.external_sync_protocol")
        .tooltip("Cycle external sync protocol: MIDI Clock, MTC, LTC")
        .secondary()
        .on_press(move |_| {
            let Some(core) = &sync_proto_core else {
                return;
            };
            // Only the protocol changes here: source/enabled come
            // from the engine re-read, so an off-table source is
            // preserved instead of overwritten by the painted index.
            let (engine_protocol, engine_source, engine_enabled) = ext_sync_press_base(
                core,
                &sync_proto_endpoints.get(),
                &sync_proto_state,
                &sync_proto_source,
                &sync_proto_enabled,
            );
            let next = (engine_protocol + 1) % 3;
            if apply_external_sync_with_source(
                core,
                next,
                engine_source,
                engine_enabled,
                &sync_proto_status,
                &sync_proto_feedback,
            ) {
                sync_proto_state.set(next);
            }
        });
        let sync_source_core = self.core.clone();
        let sync_source_state = self.ext_sync_source.clone();
        let sync_source_protocol = self.ext_sync_protocol.clone();
        let sync_source_enabled = self.ext_sync_enabled.clone();
        let sync_source_readout = self.ext_sync_readout.clone();
        let sync_source_status = self.status.clone();
        let sync_source_feedback = self.transport_feedback.clone();
        let sync_source_endpoints = sync_endpoints.clone();
        let sync_source_button = ButtonView::new(format!("SRC: {sync_source_label}"))
            .action_id("audio.external_sync_source")
            .tooltip("Cycle external sync source: internal, MIDI/audio port, network")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &sync_source_core else {
                    return;
                };
                // The one press that deliberately CHANGES the
                // source. Protocol/enabled come from the engine
                // re-read; the next source advances one table
                // entry from the engine source's table position,
                // and an off-table source (no cycler position)
                // enters the table at its first entry, INTERNAL.
                let (engine_protocol, engine_source, engine_enabled) = ext_sync_press_base(
                    core,
                    &sync_source_endpoints.get(),
                    &sync_source_protocol,
                    &sync_source_state,
                    &sync_source_enabled,
                );
                let endpoints_now = sync_source_endpoints.get();
                let entries =
                    crate::ameui::shell::polling_engine::sync_source_entries(&endpoints_now);
                let (next_source, entered_from_off_table) =
                    sync_source_cycler_next(&entries, engine_source);
                if let Some(previous) = entered_from_off_table {
                    log::info!(
                        "external sync source cycler entered the table at INTERNAL \
                         from off-table source {previous:?}"
                    );
                }
                if apply_external_sync_with_source(
                    core,
                    engine_protocol,
                    next_source,
                    engine_enabled,
                    &sync_source_status,
                    &sync_source_feedback,
                ) {
                    if let Some(position) = entries.iter().position(|entry| *entry == next_source) {
                        sync_source_state.set(position as u32);
                    }
                    sync_source_readout
                        .set(readout_with_source(&sync_source_readout.get(), next_source));
                }
            });
        let sync_enable_core = self.core.clone();
        let sync_enable_state = self.ext_sync_enabled.clone();
        let sync_enable_protocol = self.ext_sync_protocol.clone();
        let sync_enable_source = self.ext_sync_source.clone();
        let sync_enable_status = self.status.clone();
        let sync_enable_feedback = self.transport_feedback.clone();
        let sync_enable_endpoints = sync_endpoints.clone();
        let sync_enable_button = ButtonView::new("EXTERNAL SYNC")
            .action_id("audio.external_sync_toggle")
            .tooltip("Enable external sync (MIDI Clock / MTC / LTC chase)")
            .on_press(move |_| {
                let Some(core) = &sync_enable_core else {
                    return;
                };
                // Only `enabled` flips here: protocol/source come from
                // the engine re-read, so toggling preserves an
                // off-table source instead of overwriting it with the
                // painted index.
                let (engine_protocol, engine_source, engine_enabled) = ext_sync_press_base(
                    core,
                    &sync_enable_endpoints.get(),
                    &sync_enable_protocol,
                    &sync_enable_source,
                    &sync_enable_state,
                );
                let next = !engine_enabled;
                if apply_external_sync_with_source(
                    core,
                    engine_protocol,
                    engine_source,
                    next,
                    &sync_enable_status,
                    &sync_enable_feedback,
                ) {
                    sync_enable_state.set(next);
                }
            });
        let sync_enable_button = if sync_enabled_now {
            sync_enable_button.primary()
        } else {
            sync_enable_button.secondary()
        };
        // Project frame-rate cycler, in the declared cycle order
        // 24 strict → 25 → 29 → 30 strict → AUTO → 24 …: picking a
        // strict rate stores it as an auto-detect-off `project_fps`
        // and re-applies the current protocol/source/enabled with
        // it, so the host follower locks against the real project
        // rate; picking AUTO stores auto-detect on with the current
        // `project_fps` preserved as the nominal (ignored) fallback,
        // restoring wire-rate adoption. With nothing stored the
        // label reads AUTO (the legacy default). The press always
        // re-reads the stored settings and computes the next
        // selection from that file value (adopting it as the paint
        // hint on the read), never from the painted hint.
        let (sync_fps_now, sync_fps_auto) = sync_fps_value();
        let sync_fps_label = if sync_fps_auto {
            "FPS: AUTO".to_owned()
        } else {
            format!("FPS: {sync_fps_now}")
        };
        let sync_fps_core = self.core.clone();
        let sync_fps_protocol = self.ext_sync_protocol.clone();
        let sync_fps_source = self.ext_sync_source.clone();
        let sync_fps_enabled = self.ext_sync_enabled.clone();
        let sync_fps_status = self.status.clone();
        let sync_fps_feedback = self.transport_feedback.clone();
        let sync_fps_endpoints = sync_endpoints.clone();
        let sync_fps_button = ButtonView::new(sync_fps_label)
            .action_id("audio.external_sync_fps")
            .tooltip(
                "Cycle external sync project frame rate: 24, 25, 29, 30 strict, then AUTO (adopts the wire rate), then 24",
            )
            .secondary()
            .on_press(move |_| {
                let Some(core) = &sync_fps_core else {
                    return;
                };
                let stored = reread_stored_external_sync_settings();
                // Only the frame rate changes here: protocol/source/
                // enabled come from the engine re-read (the stored
                // snapshot above still supplies the timecode/MMC/MIDI
                // preferences), so an off-table source survives the
                // FPS press in the engine and the file.
                let (engine_protocol, engine_source, engine_enabled) = ext_sync_press_base(
                    core,
                    &sync_fps_endpoints.get(),
                    &sync_fps_protocol,
                    &sync_fps_source,
                    &sync_fps_enabled,
                );
                let Some(mut candidate) = external_sync_candidate_with_source(
                    stored,
                    engine_protocol,
                    engine_source,
                    engine_enabled,
                ) else {
                    sync_fps_feedback.set(Some(
                        "External sync rejected: invalid_sync_configuration".to_owned(),
                    ));
                    return;
                };
                let (next_fps, next_auto) = next_sync_fps_preset(
                    candidate.timecode.project_fps,
                    candidate.timecode.auto_detect_frame_rate,
                );
                candidate.timecode.project_fps = next_fps;
                candidate.timecode.auto_detect_frame_rate = next_auto;
                if apply_external_sync_settings(
                    core,
                    &candidate,
                    &sync_fps_status,
                    &sync_fps_feedback,
                ) {
                    sync_fps_status.set(if next_auto {
                        "EXTERNAL SYNC FPS AUTO".to_owned()
                    } else {
                        format!("EXTERNAL SYNC FPS {next_fps}")
                    });
                }
            });

        // Undo depth + timed-autosave interval (round-15 P3-12),
        // persist-first like the focus/mixer toggles: the preference
        // store runs first and the State mirrors (and, for undo, the
        // live engine apply) move only on a successful store, so a
        // failed write leaves the painted values untouched and the
        // next restart still reads exactly what the card shows.
        let undo_depth_now = self.undo_max_depth.get();
        let undo_depth_core = self.core.clone();
        let undo_depth_state = self.undo_max_depth.clone();
        let undo_depth_status = self.status.clone();
        let undo_depth_feedback = self.transport_feedback.clone();
        let undo_depth_button = ButtonView::new(format!("{undo_depth_now} STEPS"))
            .action_id("audio.undo_depth_cycle")
            .tooltip(
                "Cycle undo history depth (applies immediately; shrinking trims the oldest steps)",
            )
            .secondary()
            .on_press(move |_| {
                let next = next_undo_depth_preset(undo_depth_state.get());
                match crate::ui_shared::preferences::store_undo_max_depth(next) {
                    Ok(clamped) => {
                        undo_depth_state.set(clamped);
                        let applied = undo_depth_core
                            .as_ref()
                            .is_some_and(|core| core.set_undo_max_depth(clamped));
                        undo_depth_status.set(if applied {
                            format!("UNDO DEPTH {clamped}")
                        } else {
                            format!("UNDO DEPTH {clamped} (APPLIES ON RESTART)")
                        });
                    }
                    Err(_) => {
                        undo_depth_status.set("UNDO DEPTH SAVE FAILED".to_owned());
                        undo_depth_feedback.set(Some("Undo depth could not be saved".to_owned()));
                    }
                }
            });
        let autosave_secs_now = self.autosave_interval_secs.get();
        let autosave_state = self.autosave_interval_secs.clone();
        let autosave_status = self.status.clone();
        let autosave_feedback = self.transport_feedback.clone();
        let autosave_button =
            ButtonView::new(format!("AUTOSAVE {}", autosave_interval_label(autosave_secs_now)))
                .action_id("audio.autosave_interval_cycle")
                .tooltip("Cycle timed autosave interval. Off stops crash-recovery writes for edits made while off.")
                .secondary()
                .on_press(move |_| {
                    let next = next_autosave_preset(autosave_state.get());
                    match crate::ui_shared::preferences::store_autosave_interval_secs(next) {
                        Ok(clamped) => {
                            autosave_state.set(clamped);
                            autosave_status.set(if clamped == 0 {
                                "AUTOSAVE OFF — NO CRASH RECOVERY FOR NEW EDITS".to_owned()
                            } else {
                                format!(
                                    "AUTOSAVE EVERY {}",
                                    autosave_interval_label(clamped)
                                )
                            });
                        }
                        Err(_) => {
                            autosave_status.set("AUTOSAVE INTERVAL SAVE FAILED".to_owned());
                            autosave_feedback
                                .set(Some("Autosave interval could not be saved".to_owned()));
                        }
                    }
                });
        let mut history_row = vec![
            View::Caption("UNDO DEPTH".to_owned()),
            undo_depth_button.into(),
            autosave_button.into(),
        ];
        if autosave_secs_now == 0 {
            // Honest disabled semantics beside the cycler: with the
            // timed write off, edits have no crash recovery (an older
            // autosave file from an enabled session still recovers at
            // startup, but nothing new is written while off).
            history_row.push(View::Caption("NO CRASH RECOVERY".to_owned()));
        }

        let mut countin_row = vec![
            View::Caption("RECORD COUNT-IN".to_owned()),
            View::from(precount_selector).frame(Some(160), Some(32)),
        ];
        if click_auto_enable_note {
            countin_row.push(View::Caption("CLICK AUTO-ENABLES".to_owned()));
        }
        countin_row.push(View::Caption("PRE-ROLL".to_owned()));
        countin_row.push(View::from(preroll_selector).frame(Some(160), Some(32)));
        countin_row.push(View::Spacer.frame(Some(8), None));
        countin_row.push(low_latency_button.into());

        let audio_card = View::Card(vec![
            View::Wrap {
                item_spacing: 6,
                line_spacing: 6,
                children: vec![
                    icon("audio"),
                    View::Text("AUDIO".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
                    device_button.into(),
                    use_button.into(),
                    rate_button.into(),
                    buffer_button.into(),
                    reconnect_button.into(),
                    View::Caption(format!(
                        "{} devices · {} · {:.1}ms{io_rate}",
                        audio_devices,
                        if audio_ready { "READY" } else { "NO DEVICE" },
                        self.io_latency_ms.get()
                    )),
                ],
            },
            View::Wrap {
                item_spacing: 6,
                line_spacing: 6,
                children: countin_row,
            },
            View::Wrap {
                item_spacing: 6,
                line_spacing: 6,
                children: history_row,
            },
            View::Wrap {
                item_spacing: 6,
                line_spacing: 6,
                children: vec![
                    View::Caption("EXTERNAL SYNC".to_owned()),
                    sync_protocol_button.into(),
                    sync_source_button.into(),
                    sync_enable_button.into(),
                    View::Caption(self.ext_sync_readout.get()),
                ],
            },
            // The FPS cycler gets its own row: appended to the sync
            // row it paints past the card's clipped edge (no paint
            // bounds), while the readout caption after the toggle
            // is harmless when clipped.
            View::Wrap {
                item_spacing: 6,
                line_spacing: 6,
                children: vec![
                    View::Caption("PROJECT FPS".to_owned()),
                    sync_fps_button.into(),
                ],
            },
        ]);

        audio_card
    }
}
