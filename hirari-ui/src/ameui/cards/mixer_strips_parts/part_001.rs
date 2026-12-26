use crate::ameui::*;

/// Strip scale (percent of logical width) for a mixer panel of
/// `panel_width`px whose strips span `logical`px at 100%.
///
/// The full desk keeps its historical 78% floor (clamped to 120% above).
/// The arrange dock instead shrinks toward the fit percent — floored at
/// 58% so strips stay legible, capped at the old 78% — so every strip
/// fits the dock panel instead of overflowing and clipping the last
/// channels (BGV/FX) off the right edge at narrow widths.
/// Persist-then-mirror focus-mode toggle for the EQ expand button,
/// mirroring `toggle_focus_mode_action` in view.rs: the persisted
/// preference is stored first and the `focus_mode` mirror moves only
/// when the store reports success (same toggle semantics as before).
pub(crate) fn toggle_focus_mode_persist_first(
    focus_mode: &State<bool>,
    status: &State<String>,
    store: impl FnOnce(bool) -> bool,
) {
    let next = !focus_mode.get();
    let report = status.clone();
    if engine_checked(store(next), "Store focus mode", move |msg| report.set(msg)) {
        focus_mode.set(next);
    }
}

pub(crate) fn mixer_scale_percent(panel_width: u32, logical: u32, full: bool) -> u32 {
    let fit_percent = panel_width.saturating_sub(4).saturating_mul(100) / logical.max(1);
    if full {
        fit_percent.clamp(78, 120)
    } else {
        fit_percent.clamp(58, 78)
    }
}

/// Effective strip scale percent for a panel, incorporating the user's
/// preferred strip width (`strip_width_percent`, clamped to 60..=180).
///
/// Interaction with the dynamic fit (declared): the user's percent
/// multiplies the scale the historical fit system would have chosen
/// for this panel. That historical scale is the draw scale produced
/// by the old canvas sizing — `max(panel, logical_all * fit%)` wide
/// canvas over the *filtered* logical width, capped at the paint's
/// 220% clamp — so at 100% this returns exactly that historical
/// scale (fit-clamped content on narrow windows, stretch-to-fill on
/// wide ones). On narrow windows the fit percent still shrinks to
/// the surface floor (78 full / 58 dock) before the user's percent
/// is applied; beyond the floor the desk scrolls as before, just at
/// `floor * width%`. The result is clamped to 30..=220 so it always
/// matches the paint's scale clamp.
pub(crate) fn mixer_effective_scale_percent(
    panel_width: u32,
    logical_all: u32,
    logical_filtered: u32,
    full: bool,
    strip_width_percent: u32,
) -> u32 {
    let fit_percent = mixer_scale_percent(panel_width, logical_all, full);
    let historical_content = logical_all
        .saturating_mul(fit_percent)
        .div_ceil(100)
        .saturating_add(4);
    let historical_canvas = panel_width.max(historical_content).min(32_768);
    let historical_draw_percent = (f64::from(historical_canvas.saturating_sub(4)) * 100.0
        / f64::from(logical_filtered.max(1)))
    .clamp(0.0, 220.0);
    let user_percent = crate::ui_shared::preferences::clamp_mixer_strip_width_percent(Some(
        u64::from(strip_width_percent),
    ));
    (historical_draw_percent * f64::from(user_percent) / 100.0)
        .round()
        .clamp(30.0, 220.0) as u32
}

/// The scale the mixer PAINT actually uses for a canvas of
/// `canvas_width` px over `logical_filtered` logical units, capped
/// at the published effective percent (0 = unpublished yet, fall
/// back to stretch alone). Single source (round-36 P3): the paint
/// (draw_mixer) and CENTER SELECTED's `scroll_to` conversion
/// (scrollable_mixer_view below) MUST agree — at the 32 768 canvas
/// cap the paint scale drops below the effective percent
/// (32764/logical), and converting the logical offset at the
/// uncapped percent overshot the centered strip by eff/paint.
pub(crate) fn mixer_paint_scale_x(
    canvas_width: f64,
    logical_filtered: u32,
    effective_percent: u32,
) -> f64 {
    let stretch_x = ((canvas_width - 4.0) / f64::from(logical_filtered.max(1))).clamp(0.001, 2.2);
    if effective_percent > 0 {
        stretch_x
            .min(f64::from(effective_percent) / 100.0)
            .max(0.001)
    } else {
        stretch_x
    }
}

impl HirariAmeApp {
    pub(crate) fn eq_dock_view(&self, card_width: u32, card_height: u32) -> View {
        let tracks = self.tracks.get();
        let selected_track_id = self
            .selected_clip
            .get()
            .map(|(track_id, _)| track_id)
            .unwrap_or_else(|| self.piano_track.get());
        let track = tracks
            .iter()
            .find(|track| track.id == selected_track_id)
            .or_else(|| tracks.first());
        let Some(track) = track else {
            return View::CardStyled {
                children: vec![View::VStack(vec![
                    View::Text("EQUALIZER".to_owned()),
                    View::Caption("Create a track to add EQ".to_owned()),
                ])],
                padding: Some(10),
                spacing: Some(4),
                hover_color: None,
                hover_border_color: None,
                hover_duration_ms: None,
                hover_easing: None,
                hover_elevation: Some(0.0),
                hover_strength: Some(0.0),
                hover_scale: None,
                background_color: Some("#191826".to_owned()),
                border_color: Some("#272537".to_owned()),
                radius: Some(14.0),
                border: Some(true),
                border_width: None,
                corner_smoothing: Some(0.35),
                shadows: None,
            };
        };

        let eq_type = hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
        let eq_index = track
            .plugin_types
            .iter()
            .position(|plugin_type| *plugin_type == eq_type);
        let compact = self.narrow_layout.get();
        let chart_width = if compact {
            120
        } else {
            card_width.saturating_sub(28).max(220)
        };
        let chart_height = card_height.saturating_sub(68).max(86);
        // The chart is a live canvas: the response curve, spectrum and band
        // nodes paint on every frame, and the nodes are directly draggable
        // (x = frequency, y = gain) instead of being a static picture.
        let chart = View::canvas("eq_dock").frame(Some(chart_width), Some(chart_height));
        let button = if let Some(plugin_index) = eq_index {
            let bypassed = track
                .plugin_bypass
                .get(plugin_index)
                .copied()
                .unwrap_or(false);
            let core = self.core.clone();
            let tracks_state = self.tracks.clone();
            let status = self.status.clone();
            let track_id = track.id;
            // The plugin strip refuses bypass while the arrange is
            // locked and reports refusals in the status line; this
            // duplicate surface mirrors it instead of silently
            // applying (or silently dropping) the toggle.
            let toggle_locked = self.arrange_locked.get();
            let button = ButtonView::new("Toggle parametric EQ")
                .content(icon("eq_power"))
                .small()
                .tooltip(if bypassed {
                    "Enable parametric EQ"
                } else {
                    "Bypass parametric EQ"
                })
                .action_id(format!("mixer.eq.toggle.{track_id}"))
                .on_press(move |_| {
                    if toggle_locked {
                        status.set("PARAMETRIC EQ REJECTED".to_owned());
                        return;
                    }
                    let Some(core) = &core else {
                        status.set("PARAMETRIC EQ REJECTED".to_owned());
                        return;
                    };
                    if core.set_plugin_bypass(track_id, plugin_index as u32, !bypassed) {
                        tracks_state.set(HirariAmeApp::read_arrange_tracks(&core));
                        status.set(if bypassed {
                            "PARAMETRIC EQ ENABLED".to_owned()
                        } else {
                            "PARAMETRIC EQ BYPASSED".to_owned()
                        });
                    } else {
                        status.set("PARAMETRIC EQ REJECTED".to_owned());
                    }
                });
            // Filled = active, matching every other toggle in the shell:
            // an enabled EQ is filled, a bypassed one is ghosted.
            if bypassed {
                button.ghost()
            } else {
                button.secondary()
            }
        } else {
            let core = self.core.clone();
            let tracks_state = self.tracks.clone();
            let selected_track = self.piano_track.clone();
            let selected_plugin = self.selected_plugin.clone();
            let status = self.status.clone();
            let track_id = track.id;
            let plugin_index = track.plugin_types.len() as u32;
            // Plugin-strip parity (see the toggle above): a locked
            // insert refuses with the same status wording a core
            // refusal uses, instead of silently mutating the chain.
            let insert_locked = self.arrange_locked.get();
            ButtonView::new("Insert parametric EQ")
                .content(icon("power"))
                .small()
                .secondary()
                .tooltip("Insert a parametric EQ on this track")
                .action_id(format!("mixer.eq.insert.{track_id}"))
                .on_press(move |_| {
                    if insert_locked {
                        status.set("EQ INSERT FAILED".to_owned());
                        return;
                    }
                    let Some(core) = &core else {
                        status.set("EQ INSERT FAILED".to_owned());
                        return;
                    };
                    if core.add_plugin(track_id, eq_type) {
                        selected_track.set(track_id);
                        selected_plugin.set(plugin_index);
                        tracks_state.set(HirariAmeApp::read_arrange_tracks(&core));
                        status.set("PARAMETRIC EQ INSERTED".to_owned());
                    } else {
                        status.set("EQ INSERT FAILED".to_owned());
                    }
                })
        };
        // Keep the shared EQ surface compact like the reference mixer: the
        // power control sits beside its title instead of occupying a large
        // status pill at the far edge.
        let focus_mode = self.focus_mode.clone();
        let focus_status = self.status.clone();
        let expand_eq = ButtonView::new("Expand EQ workspace")
            .content(icons::sized_icon("focus", 14))
            .small()
            .ghost()
            .tooltip("Expand EQ workspace")
            .on_press(move |_| {
                toggle_focus_mode_persist_first(&focus_mode, &focus_status, |next| {
                    crate::ui_shared::preferences::store_focus_mode(next).is_ok()
                })
            });
        // Only real controls in the title row: chevron/headphone/
        // automation glyphs were bare Views styled like buttons but
        // wired to nothing, so they are gone rather than decorative.
        let title = View::HStack(vec![
            button.into(),
            View::Text("EQ".to_owned()),
            View::Spacer,
            expand_eq.into(),
        ]);
        let eq_card = View::CardStyled {
            children: vec![View::VStack(vec![title, chart])],
            padding: Some(7),
            spacing: Some(0),
            hover_color: None,
            hover_border_color: None,
            hover_duration_ms: None,
            hover_easing: None,
            hover_elevation: Some(0.0),
            hover_strength: Some(0.0),
            hover_scale: None,
            background_color: Some("#191826E8".to_owned()),
            border_color: Some("#37334D".to_owned()),
            radius: Some(14.0),
            border: Some(true),
            border_width: None,
            corner_smoothing: Some(0.35),
            shadows: None,
        };
        View::backdrop_blur(16, eq_card).material(ame_ui::view::MaterialSpec {
            kind: ame_ui::view::MaterialKind::Iridescent,
            tint: Some([0.34, 0.30, 0.48, 0.08]),
            specular_border: 24.0,
            iridescence: 0.16,
            intensity: 0.7,
            radius: 14.0,
            light_angle: 305.0,
            roughness: 0.72,
            border_width: 0.8,
            ..Default::default()
        })
    }

    pub(crate) fn mixer_dock_view(&self, width: u32, card_height: u32) -> View {
        self.scrollable_mixer_view(width, card_height, false)
    }

    pub(crate) fn mixer_desk_view(&self, width: u32, height: u32) -> View {
        // Stay in the full mixer layout when strips outnumber the visible
        // columns. Its send controls use the full strip geometry.
        self.scrollable_mixer_view(width, height, true)
    }

    fn scrollable_mixer_view(&self, width: u32, height: u32, full: bool) -> View {
        let channels = self.tracks.with(Vec::len);
        let stride = crate::ameui::shell::draw_mixer::MIXER_COLUMN_STRIDE as u32;
        let logical_all = channels as u32 * stride + 144;
        let show_hidden = self.mixer_show_hidden.get();
        let filtered_columns = self.tracks.with(|tracks| {
            crate::ameui::shell::draw_mixer::mixer_columns_filtered(tracks, show_hidden).len()
        });
        let logical_filtered = filtered_columns as u32 * stride + 144;
        // User strip width percent applied to the historical fit
        // scale (see `mixer_effective_scale_percent`). The effective
        // percent sizes the canvas content over the *filtered*
        // logical width (what the paint and pointer enumerate),
        // converts CENTER SELECTED's logical offset to pixels, and
        // is published to the paint as a scale cap — at the default
        // 100% all three reproduce the historical fit exactly.
        let effective_scale_percent = mixer_effective_scale_percent(
            width,
            logical_all,
            logical_filtered,
            full,
            self.mixer_strip_width_percent.get(),
        );
        self.mixer_effective_scale_percent
            .set(effective_scale_percent);
        let content_width = (logical_filtered * effective_scale_percent).div_ceil(100) + 4;
        let scroll_height = height + if full && content_width > width { 9 } else { 0 };
        // CENTER SELECTED (AmeUI #121): the requested logical offset
        // (63 units per column) becomes the framework's pixel command
        // at the PAINT scale (`mixer_paint_scale_x` over the capped
        // canvas width) — at the 32 768 cap the paint scale drops
        // below the effective percent, and converting at the uncapped
        // percent overshot the centered strip (round-36 P3). Under
        // the cap the two scales coincide. The framework applies it
        // on value change only (last_command keying, no getter),
        // clamped to its own [0, max_offset]; repeated CENTER presses
        // nudge the stored offset by ~1px in draw_mixer so the
        // command re-fires.
        let canvas_width = width.max(content_width).min(32_768);
        let paint_scale_x = mixer_paint_scale_x(
            f64::from(canvas_width),
            logical_filtered,
            effective_scale_percent,
        );
        let scroll_to = Some((self.mixer_scroll_offset.get() * paint_scale_x).round() as i64);
        View::HorizontalScrollView {
            width,
            scroll_to,
            children: vec![View::canvas("mixer_dock").frame(Some(canvas_width), Some(height))],
        }
        .scrollbar(ame_ui::view::ScrollbarVisibility::Always)
        .frame(Some(width), Some(scroll_height))
    }

    pub(crate) fn mixer_strips_view(&self) -> View {
        let tracks = self.tracks.get();
        let mixer_core = self.core.clone();
        let peaks = self.mixer_peaks.get();
        let strips = tracks
            .iter()
            .enumerate()
            .map(|(index, track)| {
                let track_id = track.id;
                let make_volume = || {
                    let volume_core = mixer_core.clone();
                    SliderView::new(track.volume, 0.0, 2.0)
                        .action_id(format!("mixer.volume.{}", track.id))
                        .on_change(move |value| {
                            if let Some(core) = &volume_core {
                                core.set_track_fader(track_id, value.clamp(0.0, 2.0));
                            }
                        })
                };
                let volume_name = if track.name.trim().is_empty() {
                    "Volume".to_owned()
                } else {
                    format!("Volume — {}", track.name)
                };
                let pan_name = if track.name.trim().is_empty() {
                    "Pan".to_owned()
                } else {
                    format!("Pan — {}", track.name)
                };
                let make_pan = || {
                    let pan_core = mixer_core.clone();
                    SliderView::new(track.pan, -1.0, 1.0)
                        .action_id(format!("mixer.pan.{}", track.id))
                        .on_change(move |value| {
                            if let Some(core) = &pan_core {
                                core.set_track_pan(track_id, value.clamp(-1.0, 1.0));
                            }
                        })
                };

                let mute_core = mixer_core.clone();
                let muted = track.muted;
                let mute_button = ButtonView::new("M")
                    .content(icon(if muted { "mute" } else { "speaker" }))
                    .action_id(format!("mixer.mute.{}", track.id))
                    .tooltip(if muted { "Unmute track" } else { "Mute track" })
                    .on_press(move |_| {
                        if let Some(core) = &mute_core {
                            core.set_mute(track_id, !muted);
                        }
                    });
                let solo_core = mixer_core.clone();
                let solo = track.solo;
                let solo_button = ButtonView::new("S")
                    .content(icon("headphones"))
                    .action_id(format!("mixer.solo.{}", track.id))
                    .tooltip(if solo { "Unsolo track" } else { "Solo track" })
                    .on_press(move |_| {
                        if let Some(core) = &solo_core {
                            core.set_solo(track_id, !solo);
                        }
                    });
                let arm_core = mixer_core.clone();
                let arm_feedback = self.transport_feedback.clone();
                let armed = track.record_armed;
                let arm_button = ButtonView::new("R")
                    .content(icon("arm"))
                    .action_id(format!("mixer.arm.{}", track.id))
                    .tooltip(if armed {
                        "Disarm recording"
                    } else {
                        "Arm recording"
                    })
                    .on_press(move |_| {
                        if let Some(core) = &arm_core {
                            let report = arm_feedback.clone();
                            engine_checked(
                                core.set_track_armed(track_id, !armed),
                                "Arm track",
                                move |msg| report.set(Some(msg)),
                            );
                        }
                    });

                let mute_button = if muted {
                    mute_button.primary()
                } else {
                    mute_button.secondary()
                };
                let solo_button = if solo {
                    solo_button.primary()
                } else {
                    solo_button.secondary()
                };
                let arm_button = if armed {
                    arm_button.primary()
                } else {
                    arm_button.secondary()
                };
                let phase_core = mixer_core.clone();
                let phase_feedback = self.transport_feedback.clone();
                let phase_inverted = track.phase_inverted;
                let phase_button = ButtonView::new("ø")
                    .content(
                        View::Center(vec![View::Text("ø".to_owned())]).frame(Some(28), Some(20)),
                    )
                    .action_id(format!("mixer.phase.{}", track.id))
                    .tooltip(if phase_inverted {
                        "Phase inverted — click to restore polarity"
                    } else {
                        "Invert phase"
                    })
                    .on_press(move |_| {
                        if let Some(core) = &phase_core {
                            let report = phase_feedback.clone();
                            engine_checked(
                                core.set_phase_invert(track_id, !phase_inverted),
                                "Invert phase",
                                move |msg| report.set(Some(msg)),
                            );
                        }
                    });
                let phase_button = if phase_inverted {
                    phase_button.primary()
                } else {
                    phase_button.secondary()
                };
                let volume_db = if track.volume <= 1.0e-8 {
                    "−∞ dB".to_owned()
                } else {
                    format!("{:.1} dB", 20.0 * track.volume.clamp(0.0, 2.0).log10())
                };
                let pan_value = track.pan.clamp(-1.0, 1.0);
                let pan_label = if pan_value.abs() < 0.005 {
                    "C".to_owned()
                } else if pan_value < 0.0 {
                    format!("L {:02}", (pan_value.abs() * 100.0).round() as u32)
                } else {
                    format!("R {:02}", (pan_value * 100.0).round() as u32)
                };
                let peak_l = peaks.get(index * 2).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let peak_r = peaks
                    .get(index * 2 + 1)
                    .copied()
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
                let peak = peak_l.max(peak_r);
                let peak_db = if peak <= 1.0e-8 {
                    "−∞".to_owned()
                } else {
                    format!("{:.0}", 20.0 * peak.log10())
                };
                let delay_step = (self.sample_rate.get() / 1000.0).round().max(1.0) as u32;
                let delay_ms = if self.sample_rate.get() > 0.0 {
                    f64::from(track.delay_samples) * 1000.0 / self.sample_rate.get()
                } else {
                    0.0
                };
                let delay_feedback = self.transport_feedback.clone();
                let make_delay_button = |label: &'static str, down: bool| {
                    let delay_core = mixer_core.clone();
                    let delay_feedback = delay_feedback.clone();
                    let current = track.delay_samples;
                    ButtonView::new(label)
                        .action_id(format!(
                            "mixer.delay_{}.{}",
                            if down { "down" } else { "up" },
                            track.id
                        ))
                        .secondary()
                        .on_press(move |_| {
                            if let Some(core) = &delay_core {
                                let next = if down {
                                    current.saturating_sub(delay_step)
                                } else {
                                    current.saturating_add(delay_step).min(8192)
                                };
                                let report = delay_feedback.clone();
                                engine_checked(
                                    core.set_track_delay_samples(track_id, next),
                                    "Set track delay",
                                    move |msg| report.set(Some(msg)),
                                );
                            }
                        })
                };
                let fader_controls = View::VStack(vec![
                    View::HStack(vec![
                        View::Caption("VOL".to_owned()),
                        View::from(make_volume()).with_accessibility_name(volume_name),
                        View::Caption(volume_db),
                    ]),
                    View::HStack(vec![
                        View::Caption("PAN".to_owned()),
                        View::from(make_pan()).with_accessibility_name(pan_name),
                        View::Caption(pan_label),
                    ]),
                    View::HStack(vec![
                        View::Caption("DLY".to_owned()),
                        make_delay_button("-", true).into(),
                        View::Caption(format!("{delay_ms:.1} ms")),
                        make_delay_button("+", false).into(),
                    ]),
                ]);

                // Strip-settings clipboard entry points (the track-header
                // context menu carries the same actions): COPY captures
                // this strip's chain + gain/pan/mute/solo, PASTE applies
                // the copied strip to this track as one undo step.
                let strip_clipboard = self.strip_settings_clipboard.clone();
                let strip_status = self.status.clone();
                let strip_feedback = self.transport_feedback.clone();
                let strip_tracks = self.tracks.clone();
                let strip_locked = self.arrange_locked.get();
                let copy_core = mixer_core.clone();
                let copy_clipboard = strip_clipboard.clone();
                let copy_status = strip_status.clone();
                let copy_feedback = strip_feedback.clone();
                let copy_button = ButtonView::new("COPY STRIP")
                    .content(View::Text("COPY STRIP".to_owned()).font_size(11))
                    .action_id(format!("mixer.strip_copy.{track_id}"))
                    .tooltip("Copy this track's strip settings (chain + gain/pan/mute/solo)")
                    .secondary()
                    .on_press(move |_| {
                        if let Some(core) = &copy_core {
                            crate::ameui::cards::track_presets_card::copy_strip_settings(
                                core,
                                track_id,
                                &copy_clipboard,
                                &copy_status,
                                &copy_feedback,
                            );
                        }
                    });
                let paste_core = mixer_core.clone();
                let paste_clipboard = strip_clipboard.clone();
                let paste_status = strip_status.clone();
                let paste_feedback = strip_feedback.clone();
                let paste_button = ButtonView::new("PASTE STRIP")
                    .content(View::Text("PASTE STRIP".to_owned()).font_size(11))
                    .action_id(format!("mixer.strip_paste.{track_id}"))
                    .tooltip("Paste the copied strip settings to this track (one undo step)")
                    .secondary()
                    .disabled(strip_clipboard.get().is_none())
                    .on_press(move |_| {
                        if let Some(core) = &paste_core {
                            crate::ameui::cards::track_presets_card::paste_strip_settings(
                                core,
                                &paste_clipboard,
                                &[track_id],
                                strip_locked,
                                &strip_tracks,
                                &paste_status,
                                &paste_feedback,
                            );
                        }
                    });
                let strip_clip_row = View::HStack(vec![copy_button.into(), paste_button.into()]);

                View::Card(vec![View::VStack(vec![
                    View::HStack(vec![
                        icon("audio"),
                        View::Text(track.name.clone()),
                        View::Spacer,
                        mute_button.into(),
                        solo_button.into(),
                        arm_button.into(),
                        phase_button.into(),
                    ]),
                    View::HStack(vec![
                        icon("meter"),
                        View::Caption("L".to_owned()),
                        View::ProgressBar((peak_l * 100.0).round() as u8).grow(1),
                        View::Caption("R".to_owned()),
                        View::ProgressBar((peak_r * 100.0).round() as u8).grow(1),
                        View::Caption(format!("{peak_db} dBFS")),
                    ]),
                    fader_controls,
                    strip_clip_row,
                ])])
            })
            .collect::<Vec<_>>();

        let width = self.viewport_width.get();
        View::HorizontalScrollView {
            width,
            scroll_to: None,
            children: vec![View::HStack(strips)],
        }
        .scrollbar(ame_ui::view::ScrollbarVisibility::Always)
    }
}

pub(crate) struct PluginParameterState {
    pub index: u32,
    pub bypassed: bool,
    /// Smoothed gain-reduction amplitude (1.0 = unity) when the processor
    /// is a dynamics one; 1.0 otherwise.
    pub gr: f32,
    pub parameters: Vec<f32>,
}

pub(crate) struct PluginParameterEntry {
    pub track_id: u32,
    pub plugins: Vec<PluginParameterState>,
}

/// Parses `plugin_parameters_snapshot_json()`
/// (`[{track_id, plugins:[{index, bypassed, parameters:[f32]}]}]`).
pub(crate) fn parse_plugin_parameter_snapshot(json: &str) -> Vec<PluginParameterEntry> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(tracks) = value.as_array() else {
        return Vec::new();
    };
    tracks
        .iter()
        .filter_map(|entry| {
            let track_id = entry["track_id"].as_u64()? as u32;
            let plugins = entry["plugins"]
                .as_array()?
                .iter()
                .filter_map(|plugin| {
                    Some(PluginParameterState {
                        index: plugin["index"].as_u64()? as u32,
                        bypassed: plugin["bypassed"].as_bool().unwrap_or(false),
                        gr: plugin["gr"].as_f64().unwrap_or(1.0).clamp(0.0, 1.0) as f32,
                        parameters: plugin["parameters"]
                            .as_array()?
                            .iter()
                            .filter_map(|value| value.as_f64().map(|value| value as f32))
                            .collect(),
                    })
                })
                .collect();
            Some(PluginParameterEntry { track_id, plugins })
        })
        .collect()
}
