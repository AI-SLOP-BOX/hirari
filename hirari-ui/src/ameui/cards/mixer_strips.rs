//! DAW mixer strips shown in the lower editor dock.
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

#[cfg(test)]
mod eq_dock_tests {
    use crate::ameui::shell::draw_eq::{eq_dock_node_at, EqDockGeometry, EqDockTarget};
    use hirari_core_bridge::parametric_eq as eq;

    fn geometry() -> EqDockGeometry {
        EqDockGeometry::local(320.0, 180.0)
    }

    fn boosted_parameters() -> [f32; eq::PARAM_COUNT] {
        let mut parameters = [0.0_f32; eq::PARAM_COUNT];
        for (id, value) in parameters.iter_mut().enumerate() {
            *value = eq::to_normalized_parameter(id, eq::default_parameter(id)).unwrap_or(0.0);
        }
        parameters[eq::ID_HPF_ENABLED] = 0.0;
        parameters[eq::ID_LPF_ENABLED] = 0.0;
        parameters
    }

    fn set_band(parameters: &mut [f32; eq::PARAM_COUNT], band: usize, freq: f32, gain: f32) {
        let base = 2 + band * 4;
        parameters[base] = eq::to_normalized_parameter(base, eq::BAND_PEAK).unwrap_or(0.0);
        parameters[base + 1] = eq::to_normalized_parameter(base + 1, freq).unwrap_or(0.0);
        parameters[base + 2] = eq::to_normalized_parameter(base + 2, gain).unwrap_or(0.0);
        parameters[base + 3] = eq::to_normalized_parameter(base + 3, 1.0).unwrap_or(0.0);
    }

    #[test]
    fn frequency_axis_round_trips_through_the_log_scale() {
        let geometry = geometry();
        for frequency in [20.0_f32, 100.0, 500.0, 2_000.0, 10_000.0, 20_000.0] {
            let x = geometry.x_at_freq(frequency);
            let round_tripped = geometry.freq_at_x(x);
            let ratio = (round_tripped / frequency).max(frequency / round_tripped);
            assert!(
                ratio < 1.02,
                "{frequency} Hz must round-trip, got {round_tripped} (ratio {ratio})"
            );
        }
    }

    #[test]
    fn gain_axis_round_trips_across_the_db_window() {
        let geometry = geometry();
        for db in [-12.0_f32, -6.0, 0.0, 6.0, 12.0] {
            let y = geometry.y_at_gain(db);
            let round_tripped = geometry.gain_at_y(y);
            assert!(
                (round_tripped - db).abs() < 0.05,
                "{db} dB must round-trip, got {round_tripped}"
            );
        }
    }

    #[test]
    fn boosted_band_node_sits_where_the_analytic_curve_peaks() {
        let geometry = geometry();
        let mut parameters = boosted_parameters();
        set_band(&mut parameters, 0, 200.0, 12.0);
        // The painted node (freq/gain params) must coincide with the point
        // where the analytic response actually reaches its peak gain: the
        // node never floats away from the curve the DSP renders.
        let (node_x, node_y) = geometry.band_nodes(&parameters)[0];
        let (expected_x, expected_y) = (geometry.x_at_freq(200.0), geometry.y_at_gain(12.0));
        assert!(
            (node_x - expected_x).abs() < 1.0 && (node_y - expected_y).abs() < 1.0,
            "node at ({node_x:.1},{node_y:.1}) must match the curve peak ({expected_x:.1},{expected_y:.1})"
        );
        // The drawn node is also the hit target.
        let hit = eq_dock_node_at(&geometry, &parameters, node_x, node_y);
        assert_eq!(hit, Some(EqDockTarget::Band(0)));
        assert_eq!(eq_dock_node_at(&geometry, &parameters, 4.0, 4.0), None);
    }

    #[test]
    fn enabled_filter_handles_are_hit_targets_at_their_cutoff() {
        let geometry = geometry();
        let mut parameters = boosted_parameters();
        parameters[eq::ID_HPF_ENABLED] = 1.0;
        parameters[eq::ID_HPF_FREQ] =
            eq::to_normalized_parameter(eq::ID_HPF_FREQ, 80.0).unwrap_or(0.0);
        parameters[eq::ID_LPF_ENABLED] = 1.0;
        parameters[eq::ID_LPF_FREQ] =
            eq::to_normalized_parameter(eq::ID_LPF_FREQ, 18_000.0).unwrap_or(0.0);
        let hpf_x = geometry.x_at_freq(80.0);
        let hit = eq_dock_node_at(&geometry, &parameters, hpf_x, geometry.y_at_gain(-3.0));
        assert_eq!(
            hit,
            Some(EqDockTarget::HighPass),
            "HPF handle must be grabbable"
        );
        let lpf_x = geometry.x_at_freq(18_000.0);
        let hit = eq_dock_node_at(&geometry, &parameters, lpf_x, geometry.y_at_gain(-3.0));
        assert_eq!(
            hit,
            Some(EqDockTarget::LowPass),
            "LPF handle must be grabbable"
        );
    }

    #[test]
    fn previews_mixer_strip_phase_and_delay() {
        let Ok(output) = std::env::var("HIRARI_MIXER_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_phase_invert(track, true));
        assert!(core.set_track_delay_samples(track, 4_800));
        app.workspace_screen.set("MIXER".to_owned());
        app.screen_fade_from.set("MIXER".to_owned());
        app.screen_fade.set(1.0);
        app.show_native_mixer_controls.set(true);
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("ø").is_some(),
            "phase button must paint on the mixer strip"
        );
        harness.app_mut().screen_fade.set(1.0);
        let _ = harness.advance_time_by(std::time::Duration::from_millis(220));
        let _ = harness.refresh();
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    /// Real-handler mixer-strip clipboard: COPY STRIP on the source
    /// strip captures its chain + strip, PASTE STRIP on the target
    /// strip applies it as one undo step.
    #[test]
    fn mixer_strip_copy_paste_buttons_apply_through_real_clicks() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = crate::ameui::create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source Vox"));
                assert!(core.add_plugin(source, 1), "compressor must add");
                core.set_track_fader(source, 0.42);
                let target = core.add_audio_track();
                assert_ne!(target, 0);
                assert!(core.set_track_name(target, "Target Vox"));

                app.workspace_screen.set("MIXER".to_owned());
                app.show_native_mixer_controls.set(true);
                app.show_genesis.set(false);
                app.viewport_height.set(12000);
                app.tracks
                    .set(crate::ameui::HirariAmeApp::read_arrange_tracks(&core));
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 12000,
                    },
                )
                .unwrap();
                let _ = harness.refresh();

                let copy = harness
                    .find_button_by_action(&format!("mixer.strip_copy.{source}"))
                    .expect("COPY STRIP must paint on the source strip");
                let bounds = harness.button_bounds(copy);
                assert!(
                    matches!(harness.click_button(copy), Ok(true)),
                    "COPY STRIP click must land (bounds={bounds:?})"
                );
                assert!(
                    harness
                        .app()
                        .status
                        .get()
                        .starts_with("STRIP SETTINGS COPIED"),
                    "copy must report: {}",
                    harness.app().status.get()
                );

                let _ = harness.refresh();
                let depth_before = core.undo_depth();
                let paste = harness
                    .find_button_by_action(&format!("mixer.strip_paste.{target}"))
                    .expect("PASTE STRIP must paint on the target strip");
                let bounds = harness.button_bounds(paste);
                assert!(
                    matches!(harness.click_button(paste), Ok(true)),
                    "PASTE STRIP click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "STRIP SETTINGS PASTED · Source Vox → Target Vox"
                );
                assert_eq!(harness.app().transport_feedback.get(), None);
                assert_eq!(
                    core.undo_depth(),
                    depth_before + 1,
                    "the button paste must be one undo step"
                );

                let document = core
                    .project_document_snapshot_v2("Strip Button Test", core.get_tempo())
                    .expect("document snapshot must succeed");
                let pasted_track = document
                    .tracks
                    .iter()
                    .find(|track| track.id == target)
                    .expect("target must be in the document snapshot");
                assert_eq!(pasted_track.plugin_types, vec![1]);
                assert!(
                    (pasted_track.volume - 0.42).abs() < 1e-4,
                    "the copied fader must paste: {}",
                    pasted_track.volume
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// EQ dock toggle parity with the plugin strip: while the arrange
    /// is locked the toggle refuses in the status line without
    /// touching the bypass flag, and a core refusal (the track
    /// removed under the painted button) reports the same way
    /// instead of vanishing.
    #[test]
    fn eq_dock_toggle_refuses_while_locked_and_reports_core_refusal() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = crate::ameui::create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let eq_type =
                    hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                assert!(core.add_plugin(track, eq_type), "EQ slot must seed");
                app.workspace_screen.set("ARRANGE".to_owned());
                app.show_genesis.set(false);
                app.viewport_height.set(1400);
                app.piano_track.set(track);
                app.selected_clip.set(None);
                app.arrange_locked.set(true);
                app.tracks
                    .set(crate::ameui::HirariAmeApp::read_arrange_tracks(&core));
                let eq_bypassed = || {
                    crate::ameui::HirariAmeApp::read_arrange_tracks(&core)
                        .iter()
                        .find(|item| item.id == track)
                        .and_then(|item| item.plugin_bypass.first().copied())
                        .unwrap_or(false)
                };
                assert!(!eq_bypassed());
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();

                harness.app().status.set("IDLE".to_owned());
                let toggle = harness
                    .find_button_by_action(&format!("mixer.eq.toggle.{track}"))
                    .expect("EQ toggle must paint in the dock");
                assert!(harness.click_button(toggle).unwrap());
                assert_eq!(harness.app().status.get(), "PARAMETRIC EQ REJECTED");
                assert!(
                    !eq_bypassed(),
                    "a locked toggle must not touch the bypass flag"
                );

                harness.app().arrange_locked.set(false);
                let _ = harness.refresh();
                harness.app().status.set("IDLE".to_owned());
                let toggle = harness
                    .find_button_by_action(&format!("mixer.eq.toggle.{track}"))
                    .expect("EQ toggle must repaint after unlock");
                assert!(harness.click_button(toggle).unwrap());
                assert_eq!(harness.app().status.get(), "PARAMETRIC EQ BYPASSED");
                assert!(eq_bypassed(), "an unlocked toggle must flip the flag");

                // Core refusal: drop the track under the painted
                // button; the same click must now report instead of
                // vanishing (no refresh, so the stale button resolves).
                assert!(core.remove_track(track));
                harness.app().status.set("IDLE".to_owned());
                let toggle = harness
                    .find_button_by_action(&format!("mixer.eq.toggle.{track}"))
                    .expect("painted toggle must still resolve before any refresh");
                let _ = harness.click_button(toggle);
                assert_eq!(harness.app().status.get(), "PARAMETRIC EQ REJECTED");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// EQ dock insert parity with the plugin strip: while the arrange
    /// is locked the insert refuses with the same status wording a
    /// core refusal uses and leaves the chain empty; unlocked it
    /// inserts as before.
    #[test]
    fn eq_dock_insert_refuses_while_arrange_is_locked() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = crate::ameui::create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let eq_type =
                    hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                app.workspace_screen.set("ARRANGE".to_owned());
                app.show_genesis.set(false);
                app.viewport_height.set(1400);
                app.piano_track.set(track);
                app.selected_clip.set(None);
                app.arrange_locked.set(true);
                app.tracks
                    .set(crate::ameui::HirariAmeApp::read_arrange_tracks(&core));
                let chain = || {
                    crate::ameui::HirariAmeApp::read_arrange_tracks(&core)
                        .iter()
                        .find(|item| item.id == track)
                        .map(|item| item.plugin_types.clone())
                        .unwrap_or_default()
                };
                assert!(chain().is_empty());
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();

                harness.app().status.set("IDLE".to_owned());
                let insert = harness
                    .find_button_by_action(&format!("mixer.eq.insert.{track}"))
                    .expect("EQ insert must paint in the dock");
                assert!(harness.click_button(insert).unwrap());
                assert_eq!(harness.app().status.get(), "EQ INSERT FAILED");
                assert!(chain().is_empty(), "a locked insert must not add EQ");

                harness.app().arrange_locked.set(false);
                let _ = harness.refresh();
                harness.app().status.set("IDLE".to_owned());
                let insert = harness
                    .find_button_by_action(&format!("mixer.eq.insert.{track}"))
                    .expect("EQ insert must repaint after unlock");
                // The insert swaps this button for the toggle, so a
                // rebuild error after dispatch is acceptable; the
                // status and chain assertions below are the check.
                let _ = harness.click_button(insert);
                assert_eq!(harness.app().status.get(), "PARAMETRIC EQ INSERTED");
                assert_eq!(chain(), vec![eq_type]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Env-gated PNG: MIXER page with the native strip controls showing
    /// the COPY STRIP / PASTE STRIP row on each strip.
    #[test]
    fn strip_copy_mixer_shot() {
        let Ok(output) = std::env::var("HIRARI_STRIP_COPY_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        for name in ["Source Vox", "Target Vox", "Keys Inst"] {
            let track = if name == "Keys Inst" {
                core.add_instrument_track()
            } else {
                core.add_audio_track()
            };
            assert_ne!(track, 0);
            assert!(core.set_track_name(track, name));
        }
        app.workspace_screen.set("MIXER".to_owned());
        app.show_native_mixer_controls.set(true);
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 900,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("COPY STRIP").is_some(),
            "COPY STRIP buttons must paint on the mixer strips"
        );
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }
}

#[cfg(test)]
mod mixer_scale_percent_tests {
    use super::{mixer_effective_scale_percent, mixer_scale_percent};

    /// Logical width of the 13-channel dock overflow reported at 900px
    /// (13 strips * 63px stride + 144px master strip).
    const LOGICAL_13: u32 = 13 * 63 + 144;

    #[test]
    fn dock_shrinks_to_fit_instead_of_fixed_78_percent_floor() {
        // The ~900px-viewport dock panel is roughly 604px wide for this
        // desk; fitting it needs ~62%, not the old fixed 78% floor that
        // pushed BGV/FX off the right edge.
        assert_eq!(mixer_scale_percent(604, LOGICAL_13, false), 62);
        // Narrower still floors at 58% so strips stay legible (and the
        // panel scrolls) rather than crushing toward zero.
        assert_eq!(mixer_scale_percent(320, LOGICAL_13, false), 58);
        assert_eq!(mixer_scale_percent(0, LOGICAL_13, false), 58);
    }

    #[test]
    fn dock_caps_at_previous_78_percent_on_wide_panels() {
        // Panel widths spanning the 900 / 1240 / 1600px viewport checks:
        // once the panel is wide enough the dock keeps its old ceiling.
        assert_eq!(mixer_scale_percent(900, LOGICAL_13, false), 78);
        assert_eq!(mixer_scale_percent(1240, LOGICAL_13, false), 78);
        assert_eq!(mixer_scale_percent(1600, LOGICAL_13, false), 78);
    }

    #[test]
    fn desk_scale_is_unchanged() {
        // Full desk: same fit percent as before, floored at 78 and
        // capped at 120, for the same 900 / 1240 / 1600 panel widths.
        assert_eq!(mixer_scale_percent(900, LOGICAL_13, true), 93);
        assert_eq!(mixer_scale_percent(1240, LOGICAL_13, true), 120);
        assert_eq!(mixer_scale_percent(1600, LOGICAL_13, true), 120);
        // An intermediate fit passes through unclamped on the desk.
        assert_eq!(mixer_scale_percent(963 + 4, LOGICAL_13, true), 100);
        // And the dock passes the same intermediate fit through too.
        assert_eq!(mixer_scale_percent(800, LOGICAL_13, false), 78);
    }

    #[test]
    fn paint_scale_matches_effective_percent_under_cap_and_stretch_at_cap() {
        use super::mixer_paint_scale_x;
        // Under the 32 768 cap with content sized by the effective
        // percent, paint scale == effective percent (the historical
        // coincidence both sides relied on).
        let logical = 963u32;
        let eff = 93u32;
        let content = (logical * eff).div_ceil(100) + 4;
        let canvas = 900u32.max(content).min(32_768);
        assert_eq!(
            mixer_paint_scale_x(f64::from(canvas), logical, eff),
            0.93,
            "under-cap paint scale must equal the effective percent"
        );
        // At the cap, a huge desk's paint scale compresses to
        // 32764/logical — strictly below the effective percent, and
        // scroll_to must convert at THIS scale (round-36 P3).
        let huge_logical = 63_000u32;
        let eff_huge = 220u32;
        let capped = mixer_paint_scale_x(32_768.0, huge_logical, eff_huge);
        assert!(
            capped < f64::from(eff_huge) / 100.0,
            "capped paint scale {capped} must sit below the effective percent"
        );
        assert!((capped - 32_764.0 / 63_000.0).abs() < 1e-9);
        // Unpublished (0) falls back to stretch alone, clamped.
        let stretch_wide = mixer_paint_scale_x(1800.0, logical, 0);
        assert!((stretch_wide - 1796.0 / 963.0).abs() < 1e-12);
        let stretch_narrow = mixer_paint_scale_x(900.0, logical, 0);
        assert!((stretch_narrow - 896.0 / 963.0).abs() < 1e-12);
        assert_eq!(
            mixer_paint_scale_x(100_000.0, logical, 0),
            2.2,
            "stretch clamps at the paint's 220% ceiling"
        );
    }

    #[test]
    fn effective_scale_at_100_percent_is_the_historical_draw_scale() {
        // Narrow/mid fit: 13 tracks at 900px fit at 93%.
        assert_eq!(
            mixer_effective_scale_percent(900, LOGICAL_13, LOGICAL_13, true, 100),
            93
        );
        // Wide panel: historical paint stretched to fill, 1596/963.
        assert_eq!(
            mixer_effective_scale_percent(1600, LOGICAL_13, LOGICAL_13, true, 100),
            166
        );
        // Overflow desk sits on the 78% floor (30 tracks at 1024px).
        assert_eq!(
            mixer_effective_scale_percent(1024, 2034, 2034, true, 100),
            78
        );
        // Dock fit at 604px.
        assert_eq!(
            mixer_effective_scale_percent(604, LOGICAL_13, LOGICAL_13, false, 100),
            62
        );
        // Hidden-filtered desk: canvas sized over all 18 tracks
        // (1001px) stretched over the 15 visible columns.
        assert_eq!(
            mixer_effective_scale_percent(900, 1278, 1089, true, 100),
            92
        );
    }

    #[test]
    fn effective_scale_multiplies_the_fit_scale_by_the_user_percent() {
        // Fit still shrinks first: at 900px/13 tracks the historical
        // scale is 93%, so 170% width lands at 93 * 1.7.
        assert_eq!(
            mixer_effective_scale_percent(900, LOGICAL_13, LOGICAL_13, true, 170),
            158
        );
        // On the overflow floor the 78% floor is scaled too: 110%
        // width turns the 78% floor into 86% (content scrolls more),
        // 60% width narrows below the floor to 47%.
        assert_eq!(
            mixer_effective_scale_percent(1024, 2034, 2034, true, 110),
            86
        );
        assert_eq!(
            mixer_effective_scale_percent(1024, 2034, 2034, true, 60),
            47
        );
        // Out-of-range user percents clamp to 60..=180 before applying.
        assert_eq!(
            mixer_effective_scale_percent(900, LOGICAL_13, LOGICAL_13, true, 999),
            167
        );
        assert_eq!(
            mixer_effective_scale_percent(900, LOGICAL_13, LOGICAL_13, true, 0),
            56
        );
        // Hard cap matches the paint's 220% scale clamp.
        assert_eq!(
            mixer_effective_scale_percent(10_000, LOGICAL_13, LOGICAL_13, true, 180),
            220
        );
    }
}

#[cfg(test)]
mod expand_focus_mode_tests {
    use super::*;

    #[test]
    fn expand_focus_toggle_persists_before_mirroring() {
        let context = StateContext::default();
        let focus: State<bool> = context.state(false);
        let status: State<String> = context.state("keep".to_owned());

        // Refused store: the closure observes the mirror still at its old
        // value (persist runs first), and the mirror must not move.
        let attempted = std::rc::Rc::new(std::cell::Cell::new(None));
        let attempted_seen = attempted.clone();
        let focus_seen = focus.clone();
        toggle_focus_mode_persist_first(&focus, &status, move |next| {
            assert!(
                !focus_seen.get(),
                "mirror must not move before the store returns"
            );
            attempted_seen.set(Some(next));
            false
        });
        assert_eq!(attempted.get(), Some(true), "store must be attempted");
        assert!(!focus.get(), "refused store must not move the mirror");
        assert_eq!(status.get(), "Store focus mode FAILED");

        // Accepted store: mirror flips only after the store succeeds, and
        // no failure is reported over the previous message.
        let focus_seen = focus.clone();
        toggle_focus_mode_persist_first(&focus, &status, move |next| {
            assert!(next);
            assert!(
                !focus_seen.get(),
                "mirror must not move before the store returns"
            );
            true
        });
        assert!(focus.get(), "accepted store must move the mirror");
        assert_eq!(status.get(), "Store focus mode FAILED");
    }
}
