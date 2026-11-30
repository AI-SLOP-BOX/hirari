//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn arrange_track_inspector_view(&self, height: u32) -> View {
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
                top_radius: None,
                bottom_radius: None,
                children: vec![View::HStack(vec![
                    View::Text(value.to_owned()).font_size(12),
                    View::Spacer,
                    icon("chevron_down").frame(Some(12), Some(12)),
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
                corner_smoothing: Some(0.35),
                shadows: None,
            }
            .frame(Some(132), Some(28))
        };
        let value_field = |value: String| {
            View::CardStyled {
                top_radius: None,
                bottom_radius: None,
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
                corner_smoothing: Some(0.35),
                shadows: None,
            }
            .frame(Some(56), Some(26))
        };
        let arrange_page = self.workspace_screen.clone();
        let track_tab_page = arrange_page.clone();
        let fx_tab_page = arrange_page.clone();
        let tabs = View::CardStyled {
            top_radius: None,
            bottom_radius: None,
            children: vec![View::HStack(vec![
                View::from(
                    ButtonView::new("TRACK")
                        .small()
                        .primary()
                        .on_press(move |_| track_tab_page.set("ARRANGE".to_owned())),
                )
                .frame(Some(72), Some(30)),
                View::from(ButtonView::new("CLIP").small().ghost()).frame(Some(72), Some(30)),
                View::from(
                    ButtonView::new("FX")
                        .small()
                        .ghost()
                        .on_press(move |_| fx_tab_page.set("PLUGINS".to_owned())),
                )
                .frame(Some(72), Some(30)),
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
            corner_smoothing: Some(0.35),
            shadows: None,
        }
        .frame(Some(210), Some(36));
        let input_output = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 8,
            children: vec![
                View::HStack(vec![
                    View::Spacer.frame(Some(6), None),
                    View::Text("Input".to_owned())
                        .font_size(11)
                        .frame(Some(44), None),
                    View::Spacer,
                    route_field("In 1"),
                ]),
                View::HStack(vec![
                    View::Spacer.frame(Some(6), None),
                    View::Text("Output".to_owned())
                        .font_size(11)
                        .frame(Some(44), None),
                    View::Spacer,
                    route_field("Main"),
                ]),
                // Direct routing: additional parallel output edges into the
                // buses, on top of the implicit Main path. Cubase direct
                // routing, engine-backed (route edges are independent).
                View::HStack(vec![
                    View::Spacer.frame(Some(6), None),
                    View::Text("Direct".to_owned())
                        .font_size(11)
                        .frame(Some(44), None),
                    View::Spacer,
                    View::from(direct_routing_row(&self.core, &tracks, track.id))
                        .frame(Some(146), Some(24)),
                ]),
            ],
        };
        let monitor_state = self.monitor_mode.clone();
        let monitor_core = self.core.clone();
        let monitor_track = track.id;
        let (stored_track, stored_mode) = monitor_state.get();
        let mode = if stored_track == monitor_track {
            stored_mode
        } else {
            0
        };
        let monitor_button = |label: &'static str, next_mode: u32| {
            let state = monitor_state.clone();
            let core = monitor_core.clone();
            let selected = mode == next_mode;
            let button = ButtonView::new(label)
                .content(View::Text(label.to_owned()))
                .small()
                .action_id(format!("inspector.monitor.{monitor_track}.{next_mode}"))
                .on_press(move |_| {
                    if let Some(core) = &core {
                        let _ = core.set_track_input_monitor(monitor_track, next_mode == 1);
                    }
                    state.set((monitor_track, next_mode));
                });
            if selected {
                button.primary()
            } else {
                button.ghost()
            }
        };
        let monitor = section(vec![View::HStack(vec![
            View::Spacer.frame(Some(6), None),
            View::Text("Monitor".to_owned())
                .font_size(11)
                .frame(Some(52), None),
            View::Spacer,
            View::CardStyled {
                top_radius: None,
                bottom_radius: None,
                children: vec![View::HStack(vec![
                    View::from(monitor_button("Auto", 0)).frame(Some(52), Some(28)),
                    View::from(monitor_button("In", 1)).frame(Some(36), Some(28)),
                    View::from(monitor_button("Off", 2)).frame(Some(42), Some(28)),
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
                radius: Some(9.0),
                border: Some(true),
                corner_smoothing: Some(0.35),
                shadows: None,
            },
        ])]);
        let faders = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 8,
            children: vec![
                View::HStack(vec![
                    View::Spacer.frame(Some(6), None),
                    View::Text("Volume".to_owned())
                        .font_size(11)
                        .frame(Some(48), None),
                    View::Spacer,
                    View::from(volume).frame(Some(90), Some(24)),
                    value_field(volume_db),
                ]),
                View::HStack(vec![
                    View::Spacer.frame(Some(6), None),
                    View::Text("Pan".to_owned())
                        .font_size(11)
                        .frame(Some(48), None),
                    View::Spacer,
                    View::from(pan).frame(Some(90), Some(24)),
                    value_field(pan_label),
                ]),
            ],
        };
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
            let send_core = self.core.clone();
            let source = track.id;
            let send_name = bus.name.clone();
            let slider = SliderView::new(gain, 0.0, 1.0)
                .action_id(format!("inspector.send.{source}.{destination}"))
                .on_release(move |value| {
                    if let Some(core) = &send_core {
                        let gain = value.clamp(0.0, 1.0);
                        let _ = core.set_send_route(source, destination, gain, false, gain > 0.0);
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
                top_radius: None,
                bottom_radius: None,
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
                corner_smoothing: Some(0.35),
                shadows: None,
            }
            .frame(Some(20), Some(20));
            sends_rows.push(View::HStack(vec![
                View::Spacer.frame(Some(4), None),
                send_badge,
                View::Stack {
                    axis: ame_ui::view::StackAxis::Vertical,
                    spacing: 0,
                    children: vec![
                        View::Text(send_name).font_size(11),
                        View::HStack(vec![
                            View::from(slider).frame(Some(96), Some(20)),
                            View::Caption(db).frame(Some(48), None),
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
                    .content(icon("power"))
                    .small()
                    .ghost()
                    .tooltip(if bypassed {
                        "Enable effect"
                    } else {
                        "Bypass effect"
                    })
                    .action_id(format!("inspector.fx.bypass.{index}"))
                    .on_press(move |_| {
                        if let Some(core) = &bypass_core {
                            if core.set_plugin_bypass(track_id, index as u32, !bypassed) {
                                bypass_tracks.set(parse_arrange_tracks(
                                    &core.get_project_layout_json(),
                                    |samples| core.samples_to_beats(samples),
                                ));
                            }
                        }
                    });
                let label = match *plugin_type {
                    hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE => {
                        "EQ".to_owned()
                    }
                    1 => "Compressor".to_owned(),
                    5 => "De-Esser".to_owned(),
                    3 => "Saturation".to_owned(),
                    _ => plugin_name(*plugin_type, index),
                };
                let fx_row = View::HStack(vec![
                    View::from(bypass_button).frame(Some(24), Some(28)),
                    View::Text(label).font_size(11).frame(Some(76), Some(24)),
                    View::Spacer,
                    effect_sparkline(*plugin_type),
                    View::from(ButtonView::new("⋯").small().ghost()).frame(Some(18), Some(28)),
                ]);
                fx_rows.push(View::HStack(vec![
                    View::Spacer.frame(Some(4), None),
                    View::CardStyled {
                        top_radius: None,
                        bottom_radius: None,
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
                        corner_smoothing: Some(0.35),
                        shadows: None,
                    }
                    .frame(Some(204), Some(30)),
                ]));
            }
        }
        let effects = section(fx_rows);
        // Render in Place: bounce this track (inserts included) through the
        // stem bounce and load the result on a new audio track, the way
        // Cubase's Render in Place freezes edits into editable audio.
        let render_track_id = track.id;
        let render_source_name = track.name.clone();
        let render_core = self.core.clone();
        let render_tracks = self.tracks.clone();
        let render_status = self.status.clone();
        let render_process = std::process::id();
        let render_button = ButtonView::new("RENDER IN PLACE")
            .small()
            .secondary()
            .action_id(format!("inspector.render.{}", track.id))
            .tooltip("Bounce this track with its effects to a new audio track")
            .on_press(move |_| {
                let Some(core) = &render_core else { return };
                let dir = std::env::temp_dir().join(format!(
                    "hirari-render-in-place-{}-{}",
                    render_process,
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos()
                ));
                if std::fs::create_dir_all(&dir).is_err() {
                    render_status.set("RENDER IN PLACE FAILED: COULD NOT CREATE TEMP DIR".to_owned());
                    return;
                }
                let diagnostic = core.bounce_stems_diagnostic_json(
                    dir.to_string_lossy().as_ref(),
                    0,
                    &[render_track_id],
                    0.5,
                    false,
                    true,
                );
                let outputs = serde_json::from_str::<serde_json::Value>(&diagnostic)
                    .ok()
                    .and_then(|value| {
                        value.get("outputs").and_then(serde_json::Value::as_array).cloned()
                    })
                    .unwrap_or_default();
                let Some(rendered) = outputs.first().and_then(serde_json::Value::as_str) else {
                    render_status.set(format!(
                        "RENDER IN PLACE FAILED: {diagnostic}"
                    ));
                    let _ = std::fs::remove_dir_all(&dir);
                    return;
                };
                let new_track = core.add_track(0);
                if new_track == 0 || !core.add_region(new_track, rendered, 0.0) {
                    render_status.set("RENDER IN PLACE FAILED: TRACK REJECTED".to_owned());
                    let _ = std::fs::remove_dir_all(&dir);
                    return;
                }
                let _ = core.set_track_name(
                    new_track,
                    &format!("{} RIP", render_source_name),
                );
                // Keep the rendered file: the region references the audio on
                // disk the same way a library import does, so deleting the
                // temp dir would orphan the new clip.
                render_tracks.set(parse_arrange_tracks(
                    &core.get_project_layout_json(),
                    |samples| core.samples_to_beats(samples),
                ));
                render_status.set(format!(
                    "RENDER IN PLACE: {} -> TRACK {new_track}",
                    render_source_name
                ));
            });
        let render_row = section(vec![View::from(render_button).frame(None, Some(30))]);
        let content = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 4,
            children: vec![
                View::HStack(vec![
                    View::Spacer.frame(Some(12), None),
                    tinted_icon(track_glyph, track.color),
                    View::Text(track.name.clone()).font_size(15),
                    View::Spacer,
                    icon("more"),
                ]),
                View::Spacer.frame(Some(1), Some(10)),
                tabs,
                input_output,
                monitor,
                View::Spacer.frame(Some(1), Some(5)),
                faders,
                View::Spacer.frame(Some(1), Some(17)),
                sends,
                View::Spacer.frame(Some(1), Some(4)),
                render_row,
                effects,
            ],
        };
        View::ScrollView {
            height: height.saturating_sub(14).max(220),
            follow_bottom: false,
            scroll_to: None,
            children: vec![content],
        }
    }

    pub(crate) fn clip_inspector_view(&self) -> Option<View> {
        let tracks = self.tracks.get();
        // Clip inspector for the selected audio clip: fade in/out and
        // gain sliders, committing through the engine undo transactions
        // like the clip editor. MIDI clips have no region to edit.
        let inspector = self
            .selected_clip
            .get()
            .and_then(|(selected_track, selected_id)| {
                let clip = tracks
                    .iter()
                    .find(|track| track.id == selected_track)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == selected_id))?;
                if clip.midi || clip.id <= 0 {
                    return None;
                }
                let clip = clip.clone();
                let clip_fade_in = clip.fade_in;
                let clip_fade_out = clip.fade_out;
                let fade_core = self.core.clone();
                let fade_tracks = self.tracks.clone();
                let fade_locked = self.arrange_locked.get();
                let fade_in = SliderView::new(clip.fade_in, 0.0, 1.0)
                    .action_id(format!("clip.fade_in.{}", clip.id))
                    .disabled(fade_locked)
                    .on_release(move |value| {
                        if fade_locked {
                            return;
                        }
                        let Some(core) = &fade_core else { return };
                        core.begin_undo_transaction("Set Selected Clip Fades");
                        let accepted = core.set_region_fades(
                            selected_track,
                            clip.id as u32,
                            value,
                            clip_fade_out,
                        );
                        if accepted {
                            let _ = core.end_undo_transaction();
                            fade_tracks.set(parse_arrange_tracks(
                                &core.get_project_layout_json(),
                                |samples| core.samples_to_beats(samples),
                            ));
                        } else {
                            let _ = core.abort_undo_transaction();
                        }
                    });
                let fade_out_core = self.core.clone();
                let fade_out_tracks = self.tracks.clone();
                let fade_out = SliderView::new(clip.fade_out, 0.0, 1.0)
                    .action_id(format!("clip.fade_out.{}", clip.id))
                    .disabled(fade_locked)
                    .on_release(move |value| {
                        if fade_locked {
                            return;
                        }
                        let Some(core) = &fade_out_core else { return };
                        core.begin_undo_transaction("Set Selected Clip Fades");
                        let accepted = core.set_region_fades(
                            selected_track,
                            clip.id as u32,
                            clip_fade_in,
                            value,
                        );
                        if accepted {
                            let _ = core.end_undo_transaction();
                            fade_out_tracks.set(parse_arrange_tracks(
                                &core.get_project_layout_json(),
                                |samples| core.samples_to_beats(samples),
                            ));
                        } else {
                            let _ = core.abort_undo_transaction();
                        }
                    });
                let gain_core = self.core.clone();
                let gain_tracks = self.tracks.clone();
                let gain = SliderView::new(clip.gain, 0.0, 2.0)
                    .action_id(format!("clip.gain.{}", clip.id))
                    .disabled(fade_locked)
                    .on_release(move |value| {
                        if fade_locked {
                            return;
                        }
                        let Some(core) = &gain_core else { return };
                        core.begin_undo_transaction("Set Selected Clip Gain");
                        let accepted = core.set_region_gain(
                            selected_track,
                            clip.id as u32,
                            value.clamp(0.0, 2.0),
                        );
                        if accepted {
                            let _ = core.end_undo_transaction();
                            gain_tracks.set(parse_arrange_tracks(
                                &core.get_project_layout_json(),
                                |samples| core.samples_to_beats(samples),
                            ));
                        } else {
                            let _ = core.abort_undo_transaction();
                        }
                    });
                Some(View::HStack(vec![
                    icon("waveform"),
                    View::Text(format!("CLIP {} · {}", clip.id, clip.name)),
                    View::Caption("Fade In".to_owned()),
                    fade_in.into(),
                    View::Caption("Fade Out".to_owned()),
                    fade_out.into(),
                    View::Caption("Gain".to_owned()),
                    gain.into(),
                ]))
            });

        inspector
    }
}

fn effect_sparkline(plugin_type: u32) -> View {
    let (path, color) = match plugin_type {
        hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE => {
            ("M1 14 C8 13 10 3 17 5 S27 20 35 15 S47 3 63 8", "#68D9CD")
        }
        1 => ("M1 17 C18 17 24 15 31 12 S42 4 63 2", "#EFC75D"),
        5 => (
            "M1 13 C8 8 10 18 17 12 S25 8 31 13 S40 18 47 10 S56 6 63 12",
            "#90A8FF",
        ),
        3 => (
            "M1 16 C14 16 18 14 23 10 S31 3 35 5 S42 13 48 15 S57 16 63 16",
            "#C17AF0",
        ),
        _ => ("M1 13 C18 13 22 13 28 10 S42 7 63 8", "#A993F5"),
    };
    let source = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"20\" viewBox=\"0 0 64 20\"><path d=\"{path}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"1.8\" stroke-linecap=\"round\"/><path d=\"M1 18 H63\" stroke=\"#39364D\" stroke-width=\".7\"/></svg>"
    );
    View::Svg {
        source,
        width: 32,
        height: 20,
        fit: ame_ui::view::ImageFit::Contain,
        primary: None,
        secondary: None,
    }
}

/// One toggle chip per bus/aux destination: lit when a route edge from this
/// track exists, click flips the edge via the engine route editor.
fn direct_routing_row(
    core: &Option<std::rc::Rc<HirariCore>>,
    tracks: &[crate::ui_shared::arrange_model::ArrangeTrack],
    source_id: u32,
) -> View {
    let enabled: Vec<u32> = core
        .as_ref()
        .and_then(|core| serde_json::from_str::<serde_json::Value>(&core.audio_routes_json()).ok())
        .and_then(|routes| routes.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|route| {
            route.get("send").and_then(serde_json::Value::as_bool) == Some(false)
                && route.get("source_id").and_then(serde_json::Value::as_u64)
                    == Some(u64::from(source_id))
        })
        .filter_map(|route| {
            route
                .get("destination_id")
                .and_then(serde_json::Value::as_u64)
                .and_then(|id| u32::try_from(id).ok())
        })
        .collect();
    let mut chips: Vec<View> = Vec::new();
    for bus in tracks.iter().filter(|track| {
        track.kind.trim() == "Bus" || track.kind.trim() == "Aux"
    }) {
        let active = enabled.contains(&bus.id);
        let bus_id = bus.id;
        let bus_label = bus.name.clone();
        let toggle_core = core.clone();
        let tracks_state_bus = std::rc::Rc::new(bus.name.clone());
        let _ = tracks_state_bus;
        let chip = ButtonView::new(bus_label.clone())
            .small()
            .action_id(format!("inspector.route.{source_id}.{bus_id}"))
            .tooltip(if active {
                format!("Remove the output assignment into {bus_label}")
            } else {
                format!("Assign an output into {bus_label} (parallel edges sum into Main; the implicit Main leg is replaced while an edge is live)")
            })
            .on_press(move |_| {
                if let Some(core) = &toggle_core {
                    core.set_route(source_id, bus_id, !active);
                }
            });
        let chip = if active {
            chip.primary()
        } else {
            chip.ghost()
        };
        chips.push(View::from(chip).frame(None, Some(22)));
    }
    if chips.is_empty() {
        View::Caption("no buses".to_owned()).grow(1)
    } else {
        View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 4,
            children: chips,
        }
    }
}
