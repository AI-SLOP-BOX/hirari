(|| {

        // Piano window controls (notation precedent in `draw_notation.rs`):
        // manual scroll by 16 beats (breaks FOLLOW), the FOLLOW toggle
        // and the 32/64/128-beat span cycler. The view state lives in
        // draw_piano's thread-local stash (the press closures below
        // cannot borrow the app, so they drive it through those free
        // functions and capture only the status State for feedback; the
        // repaint rides `piano_scene_revision`). The row lives here in
        // the piano card assembly rather than inside the selector card
        // so the selector stays untouched. Default is fit-to-timeline
        // (FOLLOW OFF, the historical view); FOLLOW ON pages the
        // window with the playhead (hysteresis, bar-snapped) exactly
        // like the notation window below.
        let piano_window_header = {
            use crate::ameui::shell::draw_piano::{
                piano_resolved_window_start, piano_view_cycle_zoom, piano_view_fit_range,
                piano_view_scroll_by, piano_view_snapshot, piano_view_step_zoom,
                piano_view_toggle_follow,
            };
            let piano_view = piano_view_snapshot();
            let scroll_step = (piano_view.window_beats * 0.5).max(2.0);
            let scroll_left_status = self.status.clone();
            let scroll_left = ButtonView::new("<")
                .small()
                .ghost()
                .disabled(piano_resolved_window_start() <= 0.0)
                .tooltip(format!("Scroll piano window left {scroll_step:.0} beats (breaks FOLLOW)"))
                .action_id("piano.scroll_left")
                .on_press(move |_| {
                    let start = piano_view_scroll_by(-scroll_step);
                    scroll_left_status.set(format!("PIANO WINDOW FROM {start:.0} BEATS"));
                });
            let scroll_right_status = self.status.clone();
            let scroll_right = ButtonView::new(">")
                .small()
                .ghost()
                .tooltip(format!("Scroll piano window right {scroll_step:.0} beats (breaks FOLLOW)"))
                .action_id("piano.scroll_right")
                .on_press(move |_| {
                    let start = piano_view_scroll_by(scroll_step);
                    scroll_right_status.set(format!("PIANO WINDOW FROM {start:.0} BEATS"));
                });
            let follow_status = self.status.clone();
            let follow_button = ButtonView::new(if piano_view.follow {
                "FOLLOW ON"
            } else {
                "FOLLOW OFF"
            })
            .small()
            .tooltip("Piano roll window follows the playhead")
            .action_id("piano.follow_toggle")
            .on_press(move |_| {
                let follow = piano_view_toggle_follow();
                follow_status.set(if follow {
                    "PIANO FOLLOW ON".to_owned()
                } else {
                    "PIANO FOLLOW OFF".to_owned()
                });
            });
            let follow_button: View = if piano_view.follow {
                follow_button.primary().into()
            } else {
                follow_button.secondary().into()
            };
            let zoom_status = self.status.clone();
            let zoom_button = ButtonView::new(format!("ZOOM {:.0}", piano_view.window_beats))
                .small()
                .ghost()
                .tooltip("Cycle piano window span (4 to 128 beats)")
                .action_id("piano.zoom_cycle")
                .on_press(move |_| {
                    let beats = piano_view_cycle_zoom();
                    zoom_status.set(format!("PIANO WINDOW {beats:.0} BEATS"));
                });
            let zoom_in_status = self.status.clone();
            let zoom_in = ButtonView::new("ZOOM+")
                .small()
                .secondary()
                .content(View::Text("+".to_owned()).font_size(12))
                .tooltip("Zoom piano roll in one span step")
                .action_id("piano.zoom_in")
                .on_press(move |_| {
                    let beats = piano_view_step_zoom(true);
                    zoom_in_status.set(format!("PIANO WINDOW {beats:.0} BEATS"));
                });
            let zoom_out_status = self.status.clone();
            let zoom_out = ButtonView::new("ZOOM-")
                .small()
                .secondary()
                .content(View::Text("-".to_owned()).font_size(12))
                .tooltip("Zoom piano roll out one span step")
                .action_id("piano.zoom_out")
                .on_press(move |_| {
                    let beats = piano_view_step_zoom(false);
                    zoom_out_status.set(format!("PIANO WINDOW {beats:.0} BEATS"));
                });
            let fit_button = self.piano_window_fit_button();
            View::HStack(vec![
                View::Text("WINDOW".to_owned()),
                scroll_left.into(),
                scroll_right.into(),
                follow_button,
                zoom_out.into(),
                zoom_button.into(),
                zoom_in.into(),
                fit_button.into(),
                self.window_detach_button("midi-editor", "DETACH MIDI"),
                View::Spacer,
            ])
        };
        let piano_card =
            self.piano_workspace_card(piano_selector, piano_window_header, piano_advanced_panel);
        if matches!(active_screen.as_str(), "MIXER") {
                page_views.push(View::Wrap {
                    item_spacing: 6,
                    line_spacing: 6,
                    children: vec![
                    panel_toggle(
                        "SENDS",
                        "send",
                        "sends.toggle",
                        self.show_sends.get(),
                        self.show_sends.clone(),
                    ),
                    panel_toggle(
                        "CONTROL ROOM",
                        "headphones",
                        "control_room.toggle",
                        self.show_control_room.get(),
                        self.show_control_room.clone(),
                    ),
                    panel_toggle(
                        "VCA",
                        "audio",
                        "vca.toggle",
                        self.show_vca.get(),
                        self.show_vca.clone(),
                    ),
                    panel_toggle(
                        "SNAPSHOTS",
                        "save",
                        "mixer_snapshots.toggle",
                        self.show_snapshots.get(),
                        self.show_snapshots.clone(),
                    ),
                    panel_toggle(
                        "CHANNEL CONTROLS",
                        "automation",
                        "mixer.controls.toggle",
                        self.show_native_mixer_controls.get(),
                        self.show_native_mixer_controls.clone(),
                    ),
                    ],
                });
                if self.show_native_mixer_controls.get() {
                    page_views.push(self.mixer_strips_view());
                    page_views.push(master_card);
                } else {
                    // Desk height: the historic `vh - 288` fill,
                    // floored at 240 (not 360, which pushed the
                    // desk bottom below a 600px window), and capped
                    // by the page height minus the above-desk block
                    // (measured heading + toggle row + gaps ≈119px,
                    // reserved here as 158 with the scrollbar and
                    // first below-desk row breathing room, which
                    // also keeps a 600px window's desk at the 300px
                    // full-layout gate).
                    const MIXER_ABOVE_DESK_HEIGHT: u32 = 158;
                    const MIXER_SCROLLBAR_HEIGHT: u32 = 9;
                    let mixer_page_height = viewport_height.saturating_sub(top_chrome_height);
                    let mixer_height = viewport_height.saturating_sub(288).max(240).min(
                        mixer_page_height
                            .saturating_sub(MIXER_ABOVE_DESK_HEIGHT + MIXER_SCROLLBAR_HEIGHT)
                            .max(240),
                    );
                    page_views.push(self.mixer_desk_view(content_width, mixer_height));
                }
                if self.show_sends.get() {
                    page_views.push(sends_card);
                }
                if self.show_vca.get() {
                    page_views.push(self.vca_card_view());
                }
                if self.show_snapshots.get() {
                    page_views.push(self.mixer_snapshots_card_view());
                }
                if self.show_control_room.get() {
                    page_views.push(control_room_card);
                }
            }
else if matches!(active_screen.as_str(), "MIDI") {
                page_views.push(View::Wrap {
                    item_spacing: 6,
                    line_spacing: 6,
                    children: vec![
                    panel_toggle(
                        "CHORDS",
                        "chord",
                        "chords.toggle",
                        self.show_chords.get(),
                        self.show_chords.clone(),
                    ),
                    panel_toggle(
                        "STEPS",
                        "drum",
                        "step_seq.toggle",
                        self.show_step_seq.get(),
                        self.show_step_seq.clone(),
                    ),
                    panel_toggle(
                        "LEARN",
                        "midi",
                        "midi.toggle",
                        self.show_midi.get(),
                        self.show_midi.clone(),
                    ),
                    panel_toggle(
                        "SCORE",
                        "note",
                        "notation.toggle",
                        self.show_notation.get(),
                        self.show_notation.clone(),
                    ),
                    panel_toggle(
                        "MPE",
                        "midi",
                        "mpe.panel",
                        self.show_mpe.get(),
                        self.show_mpe.clone(),
                    ),
                    panel_toggle(
                        "EXPR",
                        "note",
                        "note_expr.panel",
                        self.show_note_expr.get(),
                        self.show_note_expr.clone(),
                    ),
                    panel_toggle(
                        "MODS",
                        "midi",
                        "midi_mod.toggle",
                        self.show_midi_modifiers.get(),
                        self.show_midi_modifiers.clone(),
                    ),
                    panel_toggle(
                        "PADS",
                        "chord",
                        "chord_pads.toggle",
                        self.show_chord_pads.get(),
                        self.show_chord_pads.clone(),
                    ),
                    panel_toggle(
                        "ARPEG",
                        "midi",
                        "arpeggiator.panel",
                        self.show_arpeggiator.get(),
                        self.show_arpeggiator.clone(),
                    ),
                    panel_toggle(
                        "SMPL",
                        "synth",
                        "sampler.panel",
                        self.show_sampler.get(),
                        self.show_sampler.clone(),
                    ),
                    ],
                });
                page_views.push(piano_card);
                if self.piano_track.get() != 0 {
                    page_views.push(self.track_versions_card_view());
                }
                if self.show_chords.get() {
                    page_views.push(chord_lane_card);
                }
                if self.show_step_seq.get() {
                    page_views.push(step_seq_card);
                }
                if self.show_midi.get() {
                    page_views.push(midi_learn_card);
                }
                if self.show_mpe.get() {
                    page_views.push(mpe_card);
                }
                if self.show_note_expr.get() {
                    page_views.push(note_expression_card);
                }
                if self.show_midi_modifiers.get() {
                    page_views.push(midi_modifiers_card);
                }
                if self.show_chord_pads.get() {
                    page_views.push(chord_pads_card);
                }
                if self.show_arpeggiator.get() {
                    page_views.push(arpeggiator_card);
                }
                if self.show_sampler.get() {
                    page_views.push(sampler_card);
                }
                if self.show_notation.get() {
                    page_views.push(self.notation_workspace_card());
                }
            }
else if matches!(active_screen.as_str(), "AUDIO") {
                let audio_clip_selected = self.has_selected_audio_clip();
                page_views.push(waveform_card);
                if audio_clip_selected {
                    page_views.push(audio_edit_card);
                    page_views.push(flex_card);
                } else {
                    // Both empty cards are one-line hints — side by side
                    // keeps them compact and unfilled space off the page.
                    page_views.push(View::HStack(vec![
                        audio_edit_card.grow(1),
                        flex_card.grow(1),
                    ]));
                }
                page_views.push(self.audio_track_versions_card_view());
                page_views.extend([spatial_card, comping_card]);
                page_views.push(self.recording_recovery_card());
                page_views.push(openutau_card);
            }
else if matches!(active_screen.as_str(), "PLUGINS") {
                if let Some(plugin_strip) = plugin_strip {
                    page_views.push(View::HStack(vec![synth_card.grow(1), plugin_strip.grow(1)]));
                } else {
                    page_views.push(synth_card);
                }
                page_views.push(plugin_manager_card);
                page_views.push(track_presets_card);
            }
else if matches!(active_screen.as_str(), "MASTER") {
                page_views.push(View::HStack(vec![
                    panel_toggle(
                        "SPECTRUM",
                        "spectrum",
                        "spectrum.toggle",
                        self.show_spectrum.get(),
                        self.show_spectrum.clone(),
                    ),
                    panel_toggle(
                        "CONTROL ROOM",
                        "headphones",
                        "control_room.toggle",
                        self.show_control_room.get(),
                        self.show_control_room.clone(),
                    ),
                    panel_toggle(
                        "VCA",
                        "audio",
                        "vca.toggle",
                        self.show_vca.get(),
                        self.show_vca.clone(),
                    ),
                    panel_toggle(
                        "SNAPSHOTS",
                        "save",
                        "mixer_snapshots.toggle",
                        self.show_snapshots.get(),
                        self.show_snapshots.clone(),
                    ),
                ]));
                page_views.push(master_card);
                if self.show_spectrum.get() {
                    let panel_height = viewport_height.saturating_sub(360).max(280);
                    let chart_height = panel_height.saturating_sub(82).max(180);
                    let chart_width = content_width.saturating_sub(40).max(640);
                    let grid = View::Svg {
                        source: include_str!("../../../resources/mixer/spectrum_grid.svg").to_owned(),
                        width: chart_width,
                        height: chart_height,
                        fit: ame_ui::view::ImageFit::Fill,
                        primary: None,
                        secondary: None,
                    };
                    let spectrum = View::Positioned {
                        top: Some(0),
                        right: Some(0),
                        bottom: Some(26),
                        left: Some(0),
                        child: Box::new(View::canvas("spectrum")),
                    };
                    let spectrum_live = {
                        let frame = self.plots.snapshot().spectrum;
                        frame.len() >= 2
                            && frame.iter().any(|value| value.is_finite() && *value > 0.02)
                    };
                    let mut chart_children = vec![grid, spectrum];
                    if !spectrum_live {
                        chart_children.push(View::Center(vec![View::Caption(
                            "No spectrum data — start playback to measure".to_owned(),
                        )
                        .font_size(12)]));
                    }
                    let chart =
                        View::ZStack(chart_children).frame(Some(chart_width), Some(chart_height));
                    let frequency_labels = [
                        "20 Hz", "50", "100", "200", "500", "1k", "2k", "5k", "10k", "20k Hz",
                    ]
                    .into_iter()
                    .map(|label| {
                        View::Center(vec![View::Text(label.to_owned()).font_size(10)])
                            .frame(Some(chart_width / 10), Some(18))
                    })
                    .collect::<Vec<_>>();
                    let panel = frosted_frame(
                        vec![View::VStack(vec![
                            View::HStack(vec![
                                icon("spectrum"),
                                View::Text("SPECTRUM ANALYZER".to_owned()),
                            ]),
                            chart,
                            View::Stack {
                                axis: ame_ui::view::StackAxis::Horizontal,
                                spacing: 0,
                                children: frequency_labels,
                            },
                        ])],
                        "#171522E8",
                        "#4B4465",
                        16.0,
                        10,
                        8,
                        18,
                    )
                    .frame(None, Some(panel_height));
                    page_views.push(panel);
                }
                if self.show_vca.get() {
                    page_views.push(self.vca_card_view());
                }
                if self.show_snapshots.get() {
                    page_views.push(self.mixer_snapshots_card_view());
                }
                if self.show_control_room.get() {
                    page_views.push(control_room_card);
                }
            }
else if matches!(active_screen.as_str(), "PROJECT") {
                page_views.push(View::HStack(vec![
                    panel_toggle(
                        "SYSTEMS",
                        "cpu",
                        "diagnostics.toggle",
                        self.show_diagnostics.get(),
                        self.show_diagnostics.clone(),
                    ),
                    panel_toggle(
                        "MOUFU HUB",
                        "plugin",
                        "moufu.toggle",
                        self.show_moufu.get(),
                        self.show_moufu.clone(),
                    ),
                    panel_toggle(
                        "INSIGHTS",
                        "spectrum",
                        "insights.toggle",
                        self.show_insights.get(),
                        self.show_insights.clone(),
                    ),
                ]));
                page_views.extend([
                    export_card,
                    self.recording_recovery_card(),
                    View::grid(2, 12, vec![tempo_card, markers_card]),
                    View::grid(2, 12, vec![audio_card, video_card]),
                    stacks_card,
                ]);
                page_views.push(self.backup_recovery_card_view());
                if self.show_diagnostics.get() {
                    page_views.push(diagnostics_card);
                }
                if self.show_moufu.get() {
                    page_views.push(moufu_card);
                }
                if self.show_insights.get() {
                    page_views.push(self.insights_card_view());
                }
                if self.show_video.get() {
                    page_views.push(View::canvas("video").frame(None, Some(220)));
                }
                // Trailing on the page, after every pre-existing PROJECT
                // sibling: appending here keeps the retained-layout
                // slot paths of the cards above untouched.
                page_views.push(history_card);
                page_views.push(pool_card);
                page_views.push(versions_card);
                page_views.push(self.workspace_layouts_card_view());
            } else {
                // ARRANGE is composed into the full editing desk below,
                // alongside the browser, inspector and mixer dock.
            }
        let tracks = self.tracks.get();
        // Plugin parameter strip for the selected plugin of the selected
        // track (normalized 0..1 sliders, as in the plugin UI).
        if let Some(core) = &self.core {
            let params_track = tracks
                .iter()
                .find(|track| active_screen == "PLUGINS" && track.id == self.piano_track.get());
            if let Some(track) = params_track {
                let params_track_id = track.id;
                let plugin_count = track.plugin_types.len() as u32;
                if plugin_count > 0 {
                    let plugin_index = self.selected_plugin.get().min(plugin_count - 1);
                    let mut parameters =
                        core.get_plugin_parameter_controls(params_track_id, plugin_index);
                    if !parameters.is_empty() {
                        for parameter in &mut parameters {
                            if parameter.name.trim().is_empty() {
                                parameter.name = format!("Parameter {}", parameter.id);
                            }
                        }
                        let query = self.plugin_parameter_query.get();
                        let needle = query.trim().to_lowercase();
                        if !needle.is_empty() {
                            parameters.retain(|parameter| {
                                parameter.name.to_lowercase().contains(&needle)
                            });
                        }
                        let count = parameters.len();
                        const PARAMETERS_PER_PAGE: usize = 20;
                        let last_page = count.saturating_sub(1) / PARAMETERS_PER_PAGE;
                        let page = self
                            .plugin_parameter_page
                            .get()
                            .filter(|&(track, insert, _)| {
                                track == params_track_id && insert == plugin_index
                            })
                            .map_or(0, |(_, _, page)| page.min(last_page));
                        let first = page * PARAMETERS_PER_PAGE;
                        let end = (first + PARAMETERS_PER_PAGE).min(count);
                        let param_locked = self.arrange_locked.get();
                        let param_title = format!(
                            "PARAMETERS · {}",
                            plugin_name(
                                track.plugin_types[plugin_index as usize],
                                plugin_index as usize
                            )
                        );
                        let mut param_rows: Vec<View> = Vec::new();
                        let param_feedback = self.transport_feedback.clone();
                        for parameter in &parameters[first..end] {
                            let parameter_id = parameter.id;
                            let label = parameter.name.clone();
                            if parameter.read_only {
                                param_rows.push(View::Caption(format!("{label} · Read only")));
                                continue;
                            }
                            let value = core
                                .get_plugin_parameter(params_track_id, plugin_index, parameter_id)
                                .clamp(0.0, 1.0);
                            let is_eq = track.plugin_types[plugin_index as usize]
                                == hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
                            let is_eq_toggle = is_eq && matches!(parameter_id, 0 | 18);
                            let label = if is_eq {
                                let raw =
                                    hirari_core_bridge::parametric_eq::from_normalized_parameter(
                                        parameter_id as usize,
                                        value,
                                    )
                                    .unwrap_or_default();
                                match parameter_id {
                                    1 | 3 | 7 | 11 | 15 | 19 => {
                                        format!("{label} · {raw:.0} Hz")
                                    }
                                    4 | 8 | 12 | 16 => format!("{label} · {raw:+.1} dB"),
                                    5 | 9 | 13 | 17 => format!("{label} · Q {raw:.2}"),
                                    _ => label,
                                }
                            } else {
                                label
                            };
                            let param_core = self.core.clone();
                            let param_feedback = param_feedback.clone();
                            let action_id = format!("plugin.param.{plugin_index}.{parameter_id}");
                            if is_eq_toggle {
                                let checkbox = CheckboxView::new(label, value >= 0.5)
                                    .action_id(action_id)
                                    .disabled(param_locked)
                                    .on_toggle(move |enabled| {
                                        if !param_locked {
                                            if let Some(core) = &param_core {
                                                let report = param_feedback.clone();
                                                engine_checked(
                                                    core.set_plugin_parameter(
                                                        params_track_id,
                                                        plugin_index,
                                                        parameter_id,
                                                        if enabled { 1.0 } else { 0.0 },
                                                    ),
                                                    "Plugin parameter",
                                                    move |msg| report.set(Some(msg)),
                                                );
                                            }
                                        }
                                    });
                                param_rows.push(checkbox.into());
                            } else if is_eq
                                && hirari_core_bridge::parametric_eq::is_band_type_parameter(
                                    parameter_id as usize,
                                )
                            {
                                let selected_type = (value * 3.0).round() as u32;
                                let selector = SelectView::new(
                                    selected_type.to_string(),
                                    [
                                        SelectOption::new("0", "Peak"),
                                        SelectOption::new("1", "Low Shelf"),
                                        SelectOption::new("2", "High Shelf"),
                                        SelectOption::new("3", "Notch"),
                                    ],
                                )
                                .action_id(action_id)
                                .disabled(param_locked)
                                .on_change(move |selected| {
                                    if param_locked {
                                        return;
                                    }
                                    let Ok(selected) = selected.parse::<u32>() else {
                                        return;
                                    };
                                    if selected <= 3 {
                                        if let Some(core) = &param_core {
                                            let report = param_feedback.clone();
                                            engine_checked(
                                                core.set_plugin_parameter(
                                                    params_track_id,
                                                    plugin_index,
                                                    parameter_id,
                                                    selected as f32 / 3.0,
                                                ),
                                                "Plugin parameter",
                                                move |msg| report.set(Some(msg)),
                                            );
                                        }
                                    }
                                });
                                param_rows.push(View::HStack(vec![
                                    View::Caption(label),
                                    selector.into(),
                                ]));
                            } else {
                                let slider = SliderView::new(value, 0.0, 1.0)
                                    .action_id(action_id)
                                    .disabled(param_locked)
                                    .on_change(move |new_value| {
                                        if param_locked {
                                            return;
                                        }
                                        if let Some(core) = &param_core {
                                            let report = param_feedback.clone();
                                            engine_checked(
                                                core.set_plugin_parameter(
                                                    params_track_id,
                                                    plugin_index,
                                                    parameter_id,
                                                    new_value.clamp(0.0, 1.0),
                                                ),
                                                "Plugin parameter",
                                                move |msg| {
                                                    if report.get().as_deref() != Some(msg.as_str())
                                                    {
                                                        report.set(Some(msg));
                                                    }
                                                },
                                            );
                                        }
                                    });
                                param_rows
                                    .push(View::HStack(vec![View::Caption(label), slider.into()]));
                            }
                        }
                        // Preset save/load for this plugin
                        // on_save_preset/on_load_preset via native dialogs).
                        let preset_pending = self.pending_preset.clone();
                        let preset_busy = pending_preset_pending(&preset_pending);
                        let preset_track = params_track_id;
                        let preset_plugin = plugin_index;
                        let mut preset_buttons = Vec::new();
                        for (label, is_save) in [("SAVE PRESET", true), ("LOAD PRESET", false)] {
                            let pending = preset_pending.clone();
                            let preset_button = ButtonView::new(label)
                                .action_id(format!(
                                    "plugin.preset.{}",
                                    if is_save { "save" } else { "load" }
                                ))
                                .secondary()
                                .disabled(preset_busy)
                                .on_press(move |_| {
                                    if pending_preset_pending(&pending) {
                                        return;
                                    }
                                    let dialog = ame_ui::platform::NativeFileDialog::new()
                                        .add_filter("Hirari Plugin Preset", &["aupreset"]);
                                    let handle = if is_save {
                                        dialog.save_file_handle()
                                    } else {
                                        dialog.pick_file_handle()
                                    };
                                    pending.borrow_mut().push_back((
                                        is_save,
                                        preset_track,
                                        preset_plugin,
                                        handle,
                                    ));
                                });
                            preset_buttons.push(preset_button.into());
                        }
                        let mut panel = vec![View::HStack(vec![
                            icon("tuning"),
                            View::Text(param_title),
                            View::Spacer,
                            View::HStack(preset_buttons),
                        ])];
                        let search_query = self.plugin_parameter_query.clone();
                        let search_page = self.plugin_parameter_page.clone();
                        let search = TextFieldView::new(query, "Find a parameter")
                            .change_action_id("plugin.params.search")
                            .on_change(move |value| {
                                search_query.set(value);
                                search_page.set(None);
                            });
                        panel.push(search.into());
                        if last_page > 0 {
                            let previous_page = self.plugin_parameter_page.clone();
                            let next_page = self.plugin_parameter_page.clone();
                            let previous = ButtonView::new("Previous")
                                .action_id("plugin.params.previous")
                                .secondary()
                                .disabled(page == 0)
                                .on_press(move |_| {
                                    previous_page.set(Some((
                                        params_track_id,
                                        plugin_index,
                                        page.saturating_sub(1),
                                    )));
                                });
                            let next = ButtonView::new("Next")
                                .action_id("plugin.params.next")
                                .secondary()
                                .disabled(page == last_page)
                                .on_press(move |_| {
                                    next_page.set(Some((
                                        params_track_id,
                                        plugin_index,
                                        (page + 1).min(last_page),
                                    )));
                                });
                            panel.push(View::HStack(vec![
                                View::Caption(format!("{}–{end} / {count}", first + 1)),
                                View::Spacer,
                                previous.into(),
                                next.into(),
                            ]));
                        }
                        if param_rows.is_empty() {
                            panel.push(View::Caption("No matching parameters".to_owned()));
                        } else {
                            panel.push(View::grid(2, 10, param_rows));
                        }
                        page_views.push(View::Card(vec![View::VStack(panel)]));
                    }
                }
            }
        }
        // Audio library: folder scan, search
        // filter, per-asset preview and import to the piano track.
        let library_assets = self.library_assets.get();
        let library_filter = self.library_query.get().to_lowercase();
        let scan_pending = self.pending_library.clone();
        let scan_busy = dialog_slot_pending(&scan_pending);
        let scan_save_dialog_open = self.save_dialog_open.clone();
        let scan_status = self.status.clone();
        // IMPORT queues the asset onto the piano track, so it is only
        // enabled while a track is selected — the same `piano_track`
        // state the import handler reads (its zero-track early return
        // is unreachable behind this disabled state).
        let import_target_selected = self.piano_track.get() != 0;
        let scan_button = ButtonView::new("SCAN")
            .action_id("library.scan")
            .secondary()
            // #131: the guarded on_press below is the only click
            // path; ActionInvoked delivery would re-enter the same
            // launch centrally (previously absorbed by the pending
            // guard). invoke_action/harness dispatch is unaffected.
            .press_handling(ame_ui::view::ButtonPressHandling::LocalOnly)
            .disabled(scan_busy)
            .on_press(move |_| {
                if scan_save_dialog_open.get() || dialog_slot_pending(&scan_pending) {
                    scan_status.set("LIBRARY SCAN: ANOTHER FILE DIALOG IS OPEN".to_owned());
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new();
                store_dialog_handle(&scan_pending, dialog.pick_folder_handle());
            });
    include!("describe_library_browser.rs")

})()
