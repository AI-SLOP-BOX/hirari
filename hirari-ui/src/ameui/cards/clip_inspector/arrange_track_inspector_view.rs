

impl HirariAmeApp {


    pub(crate) fn arrange_track_inspector_view(&self, height: u32) -> View {

        let width = self.arrange_desk_widths().2.saturating_sub(14);
        let value_width = 56;
        let field_width = width.saturating_sub(48);
        let mutating_slider_width = width.saturating_sub(value_width + 56);
        let row = |children| View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 5,
            children,
        };
        let tracks = self.tracks.get();
        let track = tracks
            .iter()
            .find(|track| track.id == self.piano_track.get())
            .or_else(|| tracks.first());
        let Some(track) = track else {
            return View::Caption("Select a track to inspect it.".to_owned());
        };
        let track_glyph = match track.name.as_str() {
            "Drums" => "drum",
            "Sub" => "synth_filter",
            "Chords" => "chord",
            "Lead" => "synth",
            "Vocals" | "BGV" => "vocal",
            "FX" => "effects",
            _ => "audio",
        };
        let core = self.core.clone();
        let volume_track = track.id;
        let volume_core = core.clone();
        let volume_db = if track.volume <= 0.000_001 {
            "−∞ dB".to_owned()
        } else {
            format!("{:.1} dB", 20.0 * track.volume.log10())
        };
        let volume = SliderView::new(track.volume, 0.0, 2.0)
            .action_id(format!("inspector.volume.{}", track.id))
            .on_change(move |value| {
                if let Some(core) = &volume_core {
                    core.set_track_fader(volume_track, value.clamp(0.0, 2.0));
                }
            });
        let pan_track = track.id;
        let pdc_text = core.as_ref().map_or_else(
            || pdc_readout(0.0, 0.0),
            |core| {
                pdc_readout(
                    core.get_track_latency_ms(track.id),
                    core.get_track_pdc_compensation_ms(track.id),
                )
            },
        );
        let pan_core = core;
        let pan_value = track.pan.clamp(-1.0, 1.0);
        let pan_label = if pan_value.abs() < 0.005 {
            "C".to_owned()
        } else if pan_value < 0.0 {
            format!("L {:02}", (pan_value.abs() * 100.0).round() as u32)
        } else {
            format!("R {:02}", (pan_value * 100.0).round() as u32)
        };
        let pan = SliderView::new(track.pan, -1.0, 1.0)
            .action_id(format!("inspector.pan.{}", track.id))
            .on_change(move |value| {
                if let Some(core) = &pan_core {
                    core.set_track_pan(pan_track, value.clamp(-1.0, 1.0));
                }
            });
        let section = |children: Vec<View>| View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 4,
            children,
        };
        let route_field = |value: &str| {
            View::CardStyled {
                children: vec![View::HStack(vec![
                    View::Text(value.to_owned()).font_size(12),
                    View::Spacer,
                ])],
                padding: Some(6),
                spacing: Some(4),
                hover_color: None,
                hover_border_color: None,
                hover_duration_ms: None,
                hover_easing: None,
                hover_elevation: Some(0.0),
                hover_strength: Some(0.0),
                hover_scale: None,
                background_color: Some("#171624".to_owned()),
                border_color: Some("#3A354C".to_owned()),
                radius: Some(8.0),
                border: Some(true),
                border_width: None,
                corner_smoothing: Some(0.35),
                shadows: None,
            }
            .frame(Some(field_width), Some(28))
        };
        let value_field = |value: String| {
            View::CardStyled {
                children: vec![View::Text(value).font_size(11)],
                padding: Some(4),
                spacing: Some(0),
                hover_color: None,
                hover_border_color: None,
                hover_duration_ms: None,
                hover_easing: None,
                hover_elevation: Some(0.0),
                hover_strength: Some(0.0),
                hover_scale: None,
                background_color: Some("#171624".to_owned()),
                border_color: Some("#3A354C".to_owned()),
                radius: Some(7.0),
                border: Some(true),
                border_width: None,
                corner_smoothing: Some(0.35),
                shadows: None,
            }
            .frame(Some(value_width), Some(26))
        };
        let arrange_page = self.workspace_screen.clone();
        let track_tab_page = arrange_page.clone();
        let fx_tab_page = arrange_page.clone();
        // Tab mode follows `selected_clip`, exactly as the inspector
        // body below does (the host swaps in the clip inspector when a
        // clip is selected): no clip → Track highlighted; a clip
        // selected → Clip highlighted. The Track tab mirrors the clip
        // inspector's `inspector.track` action and clears the clip
        // selection; the Clip tab stays enabled like the sibling
        // segmented controls (Monitor/FX) and explains the missing
        // prerequisite through transport feedback instead of silently
        // doing nothing.
        let clip_selected = self.selected_clip.get().is_some();
        let track_tab_selected_clip = self.selected_clip.clone();
        let track_tab = ButtonView::new("Track")
            .content(ame_kit::button_glyph(View::Text("Track".to_owned())))
            .small()
            .action_id("inspector.tab.track")
            .on_press(move |_| {
                track_tab_selected_clip.set(None);
                track_tab_page.set("ARRANGE".to_owned());
            });
        let track_tab = if clip_selected {
            track_tab.ghost()
        } else {
            track_tab.primary()
        };
        let clip_tab_feedback = self.transport_feedback.clone();
        let clip_tab = ButtonView::new("Clip")
            .content(ame_kit::button_glyph(View::Text("Clip".to_owned())))
            .tooltip(if clip_selected {
                "Clip inspector · editing the selected clip"
            } else {
                "Select an audio clip to edit its fades and gain"
            })
            .small()
            .action_id("inspector.tab.clip")
            .on_press(move |_| {
                if !clip_selected {
                    clip_tab_feedback
                        .set(Some("Select a clip to edit its fades and gain".to_owned()));
                }
            });
        let clip_tab = if clip_selected {
            clip_tab.primary()
        } else {
            clip_tab.ghost()
        };
        let tabs = View::CardStyled {
            children: vec![row(vec![
                View::from(track_tab).frame(Some((width - 14) / 3), Some(28)),
                View::from(clip_tab).frame(Some((width - 14) / 3), Some(28)),
                View::from(
                    ButtonView::new("FX")
                        .content(ame_kit::button_glyph(View::Text("FX".to_owned())))
                        .small()
                        .action_id("inspector.tab.fx")
                        .ghost()
                        .on_press(move |_| fx_tab_page.set("PLUGINS".to_owned())),
                )
                .frame(Some((width - 14) / 3), Some(28)),
            ])],
            padding: Some(2),
            spacing: Some(0),
            hover_color: None,
            hover_border_color: None,
            hover_duration_ms: None,
            hover_easing: None,
            hover_elevation: Some(0.0),
            hover_strength: Some(0.0),
            hover_scale: None,
            background_color: Some("#211F31".to_owned()),
            border_color: Some("#3B374D".to_owned()),
            radius: Some(11.0),
            border: Some(true),
            border_width: None,
            corner_smoothing: Some(0.35),
            shadows: None,
        }
        .frame(Some(width), Some(32));
        let output_routes = self
            .core
            .as_ref()
            .and_then(|core| {
                serde_json::from_str::<serde_json::Value>(&core.audio_routes_json()).ok()
            })
            .and_then(|routes| routes.as_array().cloned())
            .unwrap_or_default();
        let output_label = output_field_label(&output_routes, &tracks, track.id);
        let narrow_inspector = width < 190;
        let input_row = if narrow_inspector {
            View::Stack {
                axis: ame_ui::view::StackAxis::Vertical,
                spacing: 3,
                children: vec![
                    View::Text("Input".to_owned()).font_size(11),
                    self.recording_input_selector(
                        track.id,
                        matches!(track.kind.as_str(), "Audio" | "Vocal"),
                        width,
                    ),
                ],
            }
        } else {
            row(vec![
                View::Text("Input".to_owned())
                    .font_size(11)
                    .frame(Some(40), None),
                self.recording_input_selector(
                    track.id,
                    matches!(track.kind.as_str(), "Audio" | "Vocal"),
                    field_width,
                ),
            ])
        };
        let input_output = section(vec![
            input_row,
            row(vec![
                View::Text("Output".to_owned())
                    .font_size(11)
                    .frame(Some(40), None),
                route_field(&output_label),
            ]),
            row(vec![
                View::Text("Direct".to_owned())
                    .font_size(11)
                    .frame(Some(40), None),
                View::HorizontalScrollView {
                    width: field_width,
                    scroll_to: None,
                    children: vec![direct_routing_row(
                        &self.core,
                        &tracks,
                        track.id,
                        &self.transport_feedback,
                    )],
                }
                .frame(Some(field_width), Some(24)),
            ]),
        ]);
        let monitor_state = self.monitor_mode.clone();
        let monitor_core = self.core.clone();
        let monitor_track = track.id;
        let monitor_inputs = self.recording_inputs.clone();
        let monitor_feedback = self.transport_feedback.clone();
        // Display reads the engine's stored mode for this track on
        // every build (see `inspector_monitor_mode`); the session tuple
        // is only the no-core fallback and the write mirror below.
        let mode =
            inspector_monitor_mode(monitor_core.as_deref(), monitor_state.get(), monitor_track);
        let monitor_button = |label: &'static str, next_mode: u32| {
            let state = monitor_state.clone();
            let core = monitor_core.clone();
            let inputs = monitor_inputs.clone();
            let feedback = monitor_feedback.clone();
            let selected = mode == next_mode;
            let button = ButtonView::new(label)
                .content(View::Text(label.to_owned()))
                .small()
                .action_id(format!("inspector.monitor.{monitor_track}.{next_mode}"))
                .on_press(move |_| {
                    let Some(core) = &core else { return };
                    let count = core.get_audio_input_channel_count();
                    let assignment = inputs
                        .get()
                        .into_iter()
                        .find(|input| input.track_id == monitor_track);
                    let pair = assignment.as_ref().map(|input| input.channels.as_slice());
                    let left = pair.map_or(0, |channels| channels[0]);
                    let right = pair.map_or(u16::from(count > 1), |channels| {
                        *channels.get(1).unwrap_or(&channels[0])
                    });
                    // In promises an audible input now, so it still needs
                    // an available, distinct channel pair; Auto is a
                    // stored preference that takes effect when the track
                    // arms, and Off needs no input at all.
                    if next_mode == 1
                        && (count == 0
                            || left == right
                            || assignment.as_ref().is_some_and(|input| {
                                !input.is_available(&core.audio_input_device_uid(), count)
                            }))
                    {
                        feedback.set(Some("Monitoring needs an available audio input".to_owned()));
                        return;
                    }
                    let report = feedback.clone();
                    if engine_checked(
                        diagnostic_ok(&core.set_track_input_monitor_mode_diagnostic_json(
                            monitor_track,
                            next_mode,
                            u32::from(left),
                            u32::from(right),
                        )),
                        "Monitor mode",
                        move |msg| report.set(Some(msg)),
                    ) {
                        state.set((monitor_track, next_mode));
                    }
                });
            if selected {
                button.primary()
            } else {
                button.ghost()
            }
        };
        let monitor = row(vec![
            View::Text("Monitor".to_owned())
                .font_size(11)
                .frame(Some(46), None),
            View::from(monitor_button("Auto", 0)).frame(Some(33), Some(28)),
            View::from(monitor_button("In", 1)).frame(Some(28), Some(28)),
            View::from(monitor_button("Off", 2)).frame(Some(32), Some(28)),
        ]);
        // Chord-track follow (v1, apply-on-demand): ArrangeTrack carries
        // no follow field, so the checked state is read live from the
        // core at view build. The toggle only records the opt-in; APPLY
        // snaps this track's written notes onto the active chord in one
        // undo step (no live playback harmonization).
        let follow_on = self
            .core
            .as_ref()
            .is_some_and(|core| core.track_chord_follow(track.id));
        let follow_core = self.core.clone();
        let follow_feedback = self.transport_feedback.clone();
        let follow_track = track.id;
        let follow_button = ButtonView::new("FOLLOW CHORDS")
            .content(View::Center(vec![View::Text("FOLLOW".to_owned())]))
            .small()
            .action_id(format!("inspector.chord_follow.{follow_track}"))
            .tooltip(
                "Opt this track into chord-track follow · APPLY CHORD FOLLOW snaps written notes onto the active chord",
            )
            .disabled(self.core.is_none())
            .on_press(move |_| {
                let Some(core) = &follow_core else { return };
                let report = follow_feedback.clone();
                let next = !follow_on;
                if engine_checked(
                    core.set_track_chord_follow(follow_track, next),
                    "Follow chord track",
                    |msg| report.set(Some(msg)),
                ) {
                    report.set(Some(
                        if next {
                            "CHORD FOLLOW ON"
                        } else {
                            "CHORD FOLLOW OFF"
                        }
                        .to_owned(),
                    ));
                }
            });
        let follow_button = if follow_on {
            follow_button.primary()
        } else {
            follow_button.ghost()
        };
        let apply_core = self.core.clone();
        let apply_feedback = self.transport_feedback.clone();
        let apply_track = track.id;
        let apply_button = ButtonView::new("APPLY CHORD FOLLOW")
            .content(View::Center(vec![View::Text("APPLY".to_owned())]))
            .small()
            .secondary()
            .action_id(format!("inspector.chord_follow_apply.{apply_track}"))
            .tooltip(if follow_on {
                "Snap this track's written notes onto the active chord (one undo step)"
            } else {
                "Enable FOLLOW CHORDS first, then apply"
            })
            .disabled(self.core.is_none() || !follow_on)
            .on_press(move |_| {
                let Some(core) = &apply_core else { return };
                let report = apply_feedback.clone();
                if engine_checked(
                    core.apply_chord_follow_to_track(apply_track),
                    "Apply chord follow",
                    |msg| report.set(Some(msg)),
                ) {
                    report.set(Some("CHORD FOLLOW APPLIED".to_owned()));
                }
            });
        // Side-by-side stack of two equal-width buttons under the
        // label: the old 46 + 118 + 132 row was 60px wider than the
        // 214px inspector body, so APPLY was clipped off-window.
        let chord_half = width.saturating_sub(5) / 2;
        let chord_follow = section(vec![
            View::Text("Chords".to_owned()).font_size(11),
            row(vec![
                View::from(follow_button).frame(Some(chord_half), Some(28)),
                View::from(apply_button).frame(Some(chord_half), Some(28)),
            ]),
        ]);
        let faders = section(vec![
            row(vec![
                View::Text("Volume".to_owned())
                    .font_size(11)
                    .frame(Some(43), None),
                View::from(volume)
                    .with_accessibility_name("Track volume")
                    .frame(Some(mutating_slider_width), Some(32)),
                value_field(volume_db),
            ]),
            row(vec![
                View::Text("Pan".to_owned())
                    .font_size(11)
                    .frame(Some(43), None),
                View::from(pan)
                    .with_accessibility_name("Track pan")
                    .frame(Some(mutating_slider_width), Some(32)),
                value_field(pan_label),
            ]),
            row(vec![
                View::Text("PDC".to_owned())
                    .font_size(11)
                    .frame(Some(43), None),
                View::Caption(pdc_text),
            ]),
        ]);
        let sends_page = self.workspace_screen.clone();
        let sends_visible = self.show_sends.clone();
        let add_send = ButtonView::new("+")
            .small()
            .secondary()
            .tooltip("Open mixer sends")
            .action_id("inspector.sends.open")
            .on_press(move |_| {
                sends_visible.set(true);
                sends_page.set("MIXER".to_owned());
            });
        let mut sends_rows = vec![View::HStack(vec![
            View::Spacer.frame(Some(6), None),
            View::Text("Sends".to_owned()).font_size(12),
            View::Spacer,
            add_send.into(),
        ])];
        let audio_routes = self
            .core
            .as_ref()
            .and_then(|core| {
                serde_json::from_str::<serde_json::Value>(&core.audio_routes_json()).ok()
            })
            .and_then(|routes| routes.as_array().cloned())
            .unwrap_or_default();
        for route in audio_routes {
            if route.get("send").and_then(serde_json::Value::as_bool) != Some(true)
                || route.get("source_id").and_then(serde_json::Value::as_u64)
                    != Some(u64::from(track.id))
            {
                continue;
            }
            let Some(destination) = route
                .get("destination_id")
                .and_then(serde_json::Value::as_u64)
                .and_then(|id| u32::try_from(id).ok())
            else {
                continue;
            };
            let Some(bus) = tracks.iter().find(|candidate| {
                candidate.id == destination && (candidate.kind == "Bus" || candidate.kind == "Aux")
            }) else {
                continue;
            };
            let gain = route
                .get("gain")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
                .clamp(0.0, 1.0) as f32;
            let pre_fader = route
                .get("pre_fader")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let send_core = self.core.clone();
            let send_feedback = self.transport_feedback.clone();
            let source = track.id;
            let send_name = bus.name.clone();
            let send_pre_fader = pre_fader;
            let slider = SliderView::new(gain, 0.0, 1.0)
                .action_id(format!("inspector.send.{source}.{destination}"))
                .on_release(move |value| {
                    if let Some(core) = &send_core {
                        let gain = value.clamp(0.0, 1.0);
                        let report = send_feedback.clone();
                        engine_checked(
                            core.set_send_route(
                                source,
                                destination,
                                gain,
                                send_pre_fader,
                                gain > 0.0,
                            ),
                            "Set send route",
                            move |msg| report.set(Some(msg)),
                        );
                    }
                });
            let db = if gain <= 0.000_001 {
                "−∞ dB".to_owned()
            } else {
                format!("{:.1} dB", 20.0 * gain.log10())
            };
            let (send_letter, send_color) = match bus.name.as_str() {
                "Room Verb" => ("A", "#B27BE9"),
                "Delay 1/4" => ("B", "#42C9D7"),
                _ => ("•", "#6C68A5"),
            };
            let send_badge = View::CardStyled {
                children: vec![View::Text(send_letter.to_owned()).font_size(11)],
                padding: Some(0),
                spacing: Some(0),
                hover_color: None,
                hover_border_color: None,
                hover_duration_ms: None,
                hover_easing: None,
                hover_elevation: Some(0.0),
                hover_strength: Some(0.0),
                hover_scale: None,
                background_color: Some(send_color.to_owned()),
                border_color: Some(send_color.to_owned()),
                radius: Some(6.0),
                border: Some(true),
                border_width: None,
                corner_smoothing: Some(0.35),
                shadows: None,
            }
            .frame(Some(20), Some(20));
            sends_rows.push(row(vec![
                send_badge,
                View::Stack {
                    axis: ame_ui::view::StackAxis::Vertical,
                    spacing: 0,
                    children: vec![
                        View::Text(send_name).font_size(11),
                        row(vec![
                            View::from(slider).frame(Some(width.saturating_sub(88)), Some(20)),
                            View::Caption(db).frame(Some(56), None),
                        ]),
                    ],
                },
            ]));
        }
        if sends_rows.len() == 1 {
            sends_rows.push(View::Caption("No sends assigned".to_owned()));
        }
        let sends = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 8,
            children: sends_rows,
        };
        let fx_page = self.workspace_screen.clone();
        let add_fx = ButtonView::new("+")
            .small()
            .secondary()
            .tooltip("Browse instruments and effects")
            .action_id("inspector.fx.open")
            .on_press(move |_| fx_page.set("PLUGINS".to_owned()));
        let mut fx_rows = vec![View::HStack(vec![
            View::Spacer.frame(Some(6), None),
            View::Text("Track FX".to_owned()).font_size(12),
            View::Spacer,
            add_fx.into(),
        ])];
        if track.plugin_types.is_empty() {
            fx_rows.push(View::Caption("No effects inserted".to_owned()));
        } else {
            for (index, plugin_type) in track.plugin_types.iter().enumerate() {
                let track_id = track.id;
                let bypassed = track.plugin_bypass.get(index).copied().unwrap_or(false);
                let bypass_core = self.core.clone();
                let bypass_tracks = self.tracks.clone();
                let bypass_button = ButtonView::new("Power")
                    .content(ame_kit::button_glyph(icon("power")))
                    .small()
                    .tooltip(if bypassed {
                        "Enable effect"
                    } else {
                        "Bypass effect"
                    })
                    .action_id(format!("inspector.fx.bypass.{index}"))
                    .on_press(move |_| {
                        if let Some(core) = &bypass_core {
                            if core.set_plugin_bypass(track_id, index as u32, !bypassed) {
                                bypass_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                            }
                        }
                    });
                // Filled = effect enabled (the shell's active-toggle
                // convention); bypassed effects stay ghosted so the
                // row reads correctly at a glance.
                let bypass_button = if bypassed {
                    bypass_button.ghost()
                } else {
                    bypass_button.secondary()
                };
                let label = match *plugin_type {
                    hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE => {
                        "EQ".to_owned()
                    }
                    1 => "Compressor".to_owned(),
                    5 => "De-Esser".to_owned(),
                    3 => "Saturation".to_owned(),
                    _ => plugin_name(*plugin_type, index),
                };
                let fx_row = row(vec![
                    View::from(bypass_button).frame(Some(24), Some(28)),
                    View::Text(label)
                        .font_size(11)
                        .frame(Some(width.saturating_sub(80)), Some(24)),
                    effect_sparkline(*plugin_type),
                ]);
                fx_rows.push(View::HStack(vec![View::CardStyled {
                    children: vec![fx_row],
                    padding: Some(5),
                    spacing: Some(3),
                    hover_color: Some("#2B293A".to_owned()),
                    hover_border_color: Some("#5A526F".to_owned()),
                    hover_duration_ms: Some(120),
                    hover_easing: None,
                    hover_elevation: Some(0.0),
                    hover_strength: Some(0.0),
                    hover_scale: None,
                    background_color: Some("#211F30".to_owned()),
                    border_color: Some("#393548".to_owned()),
                    radius: Some(8.0),
                    border: Some(true),
                    border_width: None,
                    corner_smoothing: Some(0.35),
                    shadows: None,
                }
                .frame(Some(width), Some(30))]));
            }
        }
        let effects = section(fx_rows);
        let rendering_here = self.render_in_place.borrow().is_some();
        let render_button = if rendering_here {
            ButtonView::new("Cancel Render in Place")
                .content(ame_kit::button_glyph(icon("close")))
                .action_id("export.cancel")
                .tooltip("Cancel Render in Place")
                .disabled(self.audio_export_cancelling.get())
        } else {
            ButtonView::new("RENDER IN PLACE")
                .action_id(format!("inspector.render.{}", track.id))
                .tooltip("Bounce this track with its effects to a new audio track")
                .disabled(
                    self.audio_export_busy()
                        || self.recording_active.get()
                        || self.recording_processing.get(),
                )
        }
        .small()
        .secondary();
        // Round-13 F12 integrator wiring: RIP dry/wet + tail cyclers beside
        // the render button (options view lives in render_in_place.rs).
        // The freeze-tail cycler joins the same row (only while the track
        // is live/unfrozen): the inspector heading is already full, and
        // crowding it breaks the track-name field's hit area.
        let mut render_children = vec![
            View::from(render_button).frame(None, Some(30)),
            self.render_in_place_options_view(),
        ];
        if matches!(
            track.kind.as_str(),
            "Audio" | "Vocal" | "Midi" | "Instrument"
        ) && !self
            .core
            .as_ref()
            .is_some_and(|core| core.is_track_frozen(track.id))
        {
            render_children.push(self.freeze_tail_view());
        }
        let render_row = section(render_children);
        let freeze_control = if matches!(
            track.kind.as_str(),
            "Audio" | "Vocal" | "Midi" | "Instrument"
        ) {
            let frozen = self
                .core
                .as_ref()
                .is_some_and(|core| core.is_track_frozen(track.id));
            let label = if frozen {
                "Unfreeze track"
            } else {
                "Freeze track"
            };
            let button = ButtonView::new(label)
                .content(ame_kit::button_glyph(icons::centered_button_icon("freeze", 28, 26)))
                .action_id(format!("inspector.freeze.{}", track.id))
                .tooltip(if self.playing.get() {
                    "Stop playback to change track freeze"
                } else if frozen {
                    "Unfreeze track · return to live processing"
                } else {
                    "Freeze track · cache audio and keep clips editable"
                })
                .disabled(
                    self.core.is_none()
                        || self.playing.get()
                        || self.audio_export_busy()
                        || self.recording_active.get()
                        || self.recording_processing.get(),
                )
                .small();
            let button = if frozen {
                button.primary()
            } else {
                button.ghost()
            };
            // 52px: a small ButtonView's min-content (padding + glyph)
            // exceeds a 28px frame; the heading row then overflows
            // the inspector width and pushes this button partially
            // off-window (harness click at its center misses).
            Some(View::from(button).frame(Some(52), Some(28)))
        } else {
            None
        };
        // Deactivation toggle beside Freeze (round-14 P3): the checked
        // state is read live from the core at view build (like Freeze
        // and FOLLOW CHORDS above), so switching tracks shows each
        // track's real engine flag. Deactivated = the engine renders
        // silence and runs no DSP/plugins for this track (frozen
        // playback included) while keeping all data and settings;
        // reactivating restores processing exactly. The label names
        // the action the press performs; the tone marks the checked
        // (deactivated) state, mirroring Freeze's filled-when-state.
        let deactivated = self
            .core
            .as_ref()
            .is_some_and(|core| core.track_deactivated(track.id).unwrap_or(false));
        let deactivate_label = if deactivated {
            "Activate track"
        } else {
            "Deactivate track"
        };
        let deactivate_core = self.core.clone();
        let deactivate_feedback = self.transport_feedback.clone();
        let deactivate_track = track.id;
    include!("clip_inspector_deactivate_controls.rs")
    }
}
