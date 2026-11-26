//! DAW mixer strips shown in the lower editor dock.
use crate::ameui::*;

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
                corner_smoothing: Some(0.35),
                shadows: None,
            };
        };

        let eq_type = hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
        let eq_index = track
            .plugin_types
            .iter()
            .position(|plugin_type| *plugin_type == eq_type);
        let is_active = eq_index.is_some();
        let mut parameters = [0.0_f32; hirari_core_bridge::parametric_eq::PARAM_COUNT];
        if let (Some(core), Some(plugin_index)) = (&self.core, eq_index) {
            for (parameter_id, value) in parameters.iter_mut().enumerate() {
                *value = core
                    .get_plugin_parameter(track.id, plugin_index as u32, parameter_id as u32)
                    .clamp(0.0, 1.0);
            }
        }

        let compact = self.narrow_layout.get();
        let chart_width = if compact {
            120
        } else {
            card_width.saturating_sub(28).max(220)
        };
        let chart_height = card_height.saturating_sub(68).max(86);
        let spectrum = self.plots.snapshot().spectrum;
        let source = eq_curve_svg(
            &parameters,
            is_active,
            &spectrum,
            chart_width as f32,
            chart_height as f32,
        );
        let chart = ame_ui::view::Svg(source, chart_width, chart_height)
            .frame(Some(chart_width), Some(chart_height));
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
            let button = ButtonView::new("")
                .content(icon("eq_power"))
                .small()
                .tooltip(if bypassed {
                    "Enable parametric EQ"
                } else {
                    "Bypass parametric EQ"
                })
                .action_id(format!("mixer.eq.toggle.{track_id}"))
                .on_press(move |_| {
                    let Some(core) = &core else { return };
                    if core.set_plugin_bypass(track_id, plugin_index as u32, !bypassed) {
                        tracks_state.set(parse_arrange_tracks(
                            &core.get_project_layout_json(),
                            |samples| core.samples_to_beats(samples),
                        ));
                        status.set(if bypassed {
                            "PARAMETRIC EQ ENABLED".to_owned()
                        } else {
                            "PARAMETRIC EQ BYPASSED".to_owned()
                        });
                    }
                });
            if bypassed {
                button.secondary()
            } else {
                button.ghost()
            }
        } else {
            let core = self.core.clone();
            let tracks_state = self.tracks.clone();
            let selected_track = self.piano_track.clone();
            let selected_plugin = self.selected_plugin.clone();
            let status = self.status.clone();
            let track_id = track.id;
            let plugin_index = track.plugin_types.len() as u32;
            ButtonView::new("")
                .content(icon("power"))
                .small()
                .secondary()
                .tooltip("Insert a parametric EQ on this track")
                .on_press(move |_| {
                    let Some(core) = &core else { return };
                    if core.add_plugin(track_id, eq_type) {
                        selected_track.set(track_id);
                        selected_plugin.set(plugin_index);
                        tracks_state.set(parse_arrange_tracks(
                            &core.get_project_layout_json(),
                            |samples| core.samples_to_beats(samples),
                        ));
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
        let expand_eq = ButtonView::new("")
            .content(icon("focus").frame(Some(14), Some(14)))
            .small()
            .ghost()
            .tooltip("Expand EQ workspace")
            .on_press(move |_| focus_mode.set(!focus_mode.get()));
        let title = View::HStack(vec![
            button.into(),
            View::Text("EQ".to_owned()),
            View::Text("⌄".to_owned()),
            View::Spacer,
            icon("headphones").frame(Some(14), Some(14)),
            icon("automation").frame(Some(14), Some(14)),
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
        View::canvas("mixer_dock").frame(Some(width), Some(card_height))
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
                            let _ = core.set_track_armed(track_id, !armed);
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
                let fader_controls = View::VStack(vec![
                    View::HStack(vec![
                        View::Caption("VOL".to_owned()),
                        make_volume().into(),
                        View::Caption(volume_db),
                    ]),
                    View::HStack(vec![
                        View::Caption("PAN".to_owned()),
                        make_pan().into(),
                        View::Caption(pan_label),
                    ]),
                ]);

                View::Card(vec![View::VStack(vec![
                    View::HStack(vec![
                        icon("audio"),
                        View::Text(track.name.clone()),
                        View::Spacer,
                        mute_button.into(),
                        solo_button.into(),
                        arm_button.into(),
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
                ])])
            })
            .collect::<Vec<_>>();

        let width = if self.narrow_layout.get() { 820 } else { 1160 };
        View::HorizontalScrollView {
            width,
            children: vec![View::HStack(strips)],
        }
    }
}

fn eq_curve_svg(
    parameters: &[f32; hirari_core_bridge::parametric_eq::PARAM_COUNT],
    active: bool,
    spectrum_data: &[f32],
    width: f32,
    height: f32,
) -> String {
    use hirari_core_bridge::parametric_eq as eq;
    const LEFT: f32 = 32.0;
    const TOP: f32 = 4.0;
    let bottom = (height - 27.0).max(TOP + 20.0);
    let labels_y = height - 4.0;
    let right = (width - 4.0).max(LEFT + 40.0);
    let x_for = |frequency: f32| {
        LEFT + (frequency.clamp(eq::FREQ_MIN, eq::FREQ_MAX).log10() - eq::FREQ_MIN.log10())
            / (eq::FREQ_MAX.log10() - eq::FREQ_MIN.log10())
            * (right - LEFT)
    };
    let y_for = |gain_db: f32| TOP + (12.0 - gain_db.clamp(-12.0, 12.0)) / 24.0 * (bottom - TOP);
    let mut path = String::new();
    let mut nodes = String::new();
    let mut gains = [0.0_f32; 4];
    let mut frequencies = [100.0_f32, 500.0, 2_000.0, 8_000.0];
    let mut q_values = [1.0_f32; 4];
    let mut types = [eq::BAND_PEAK; 4];
    if active {
        for band in 0..4 {
            let base = 2 + band * 4;
            types[band] = eq::from_normalized_parameter(base, parameters[base]).unwrap_or(0.0);
            frequencies[band] = eq::from_normalized_parameter(base + 1, parameters[base + 1])
                .unwrap_or(frequencies[band]);
            gains[band] =
                eq::from_normalized_parameter(base + 2, parameters[base + 2]).unwrap_or(0.0);
            q_values[band] =
                eq::from_normalized_parameter(base + 3, parameters[base + 3]).unwrap_or(1.0);
        }
    }
    for sample in 0..96 {
        let t = sample as f32 / 95.0;
        let frequency =
            10.0_f32.powf(eq::FREQ_MIN.log10() + t * (eq::FREQ_MAX.log10() - eq::FREQ_MIN.log10()));
        let log_frequency = frequency.log2();
        let mut gain = 0.0_f32;
        for band in 0..4 {
            let width_octaves = (1.25 / q_values[band].sqrt()).clamp(0.12, 2.5);
            let distance = (log_frequency - frequencies[band].log2()) / width_octaves;
            match types[band].round() as u32 {
                1 if frequency < frequencies[band] => {
                    gain += gains[band] * (-distance.abs()).exp();
                }
                2 if frequency > frequencies[band] => {
                    gain += gains[band] * (-distance.abs()).exp();
                }
                3 => {}
                _ => gain += gains[band] * (-0.5 * distance * distance).exp(),
            }
        }
        if active && parameters[eq::ID_HPF_ENABLED] >= 0.5 {
            let cutoff =
                eq::from_normalized_parameter(eq::ID_HPF_FREQ, parameters[eq::ID_HPF_FREQ])
                    .unwrap_or(80.0);
            gain -= 18.0 / (1.0 + ((frequency / cutoff).log2() * 2.0).exp());
        }
        if active && parameters[eq::ID_LPF_ENABLED] >= 0.5 {
            let cutoff =
                eq::from_normalized_parameter(eq::ID_LPF_FREQ, parameters[eq::ID_LPF_FREQ])
                    .unwrap_or(18_000.0);
            gain -= 18.0 / (1.0 + ((cutoff / frequency).log2() * 2.0).exp());
        }
        let x = LEFT + t * (right - LEFT);
        let y = y_for(gain);
        if sample == 0 {
            path.push_str(&format!("M{x:.1},{y:.1}"));
        } else {
            path.push_str(&format!(" L{x:.1},{y:.1}"));
        }
    }
    let response_fill = if active {
        let curve = path.replacen('M', "L", 1);
        format!("M{LEFT:.1},{bottom:.1} {curve} L{right:.1},{bottom:.1} Z")
    } else {
        String::new()
    };
    for band in 0..4 {
        let x = x_for(frequencies[band]);
        let y = y_for(gains[band]);
        let color = ["#C970D7", "#78B9FA", "#66D3E1", "#F0B956"][band];
        nodes.push_str(&format!("<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"8\" fill=\"{color}\" fill-opacity=\".16\"/><circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"4.2\" fill=\"{color}\" stroke=\"#191826\" stroke-width=\"1.5\"/>"));
    }
    let hpf_frequency = if active {
        eq::from_normalized_parameter(eq::ID_HPF_FREQ, parameters[eq::ID_HPF_FREQ]).unwrap_or(80.0)
    } else {
        80.0
    };
    let lpf_frequency = if active {
        eq::from_normalized_parameter(eq::ID_LPF_FREQ, parameters[eq::ID_LPF_FREQ])
            .unwrap_or(18_000.0)
    } else {
        18_000.0
    };
    for (frequency, color, enabled, filter_gain) in [
        (
            hpf_frequency,
            "#D17AF0",
            active && parameters[eq::ID_HPF_ENABLED] >= 0.5,
            -3.0,
        ),
        (
            lpf_frequency,
            "#F4C36B",
            active && parameters[eq::ID_LPF_ENABLED] >= 0.5,
            -3.0,
        ),
    ] {
        let x = x_for(frequency);
        let y = y_for(if enabled { filter_gain } else { 0.0 });
        let opacity = if enabled { ".18" } else { ".08" };
        let fill = if enabled { color } else { "#191826" };
        nodes.push_str(&format!("<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"8\" fill=\"{color}\" fill-opacity=\"{opacity}\"/><circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"4.2\" fill=\"{fill}\" stroke=\"{color}\" stroke-width=\"1.6\"/>"));
    }
    let mut spectrum = String::new();
    let spectral_profile = [
        (0.00_f32, -10.0_f32),
        (0.13, -6.8),
        (0.23, -4.4),
        (0.33, -2.8),
        (0.47, -4.5),
        (0.57, -3.8),
        (0.67, -6.2),
        (0.80, -5.5),
        (0.90, -8.0),
        (1.00, -11.0),
    ];
    let has_live_spectrum =
        spectrum_data.len() >= 2 && spectrum_data.iter().any(|value| *value > 0.02);
    let mut random = 0xA341_316Cu32;
    let mut previous_noise = 0.0_f32;
    const SPECTRUM_SAMPLES: usize = 256;
    for sample in 0..=SPECTRUM_SAMPLES {
        let t = sample as f32 / SPECTRUM_SAMPLES as f32;
        let (profile_left, profile_right) = spectral_profile
            .windows(2)
            .find(|pair| t <= pair[1].0)
            .map(|pair| (pair[0], pair[1]))
            .unwrap_or((spectral_profile[8], spectral_profile[9]));
        let profile_t = ((t - profile_left.0) / (profile_right.0 - profile_left.0)).clamp(0.0, 1.0);
        let baseline_db = profile_left.1 + (profile_right.1 - profile_left.1) * profile_t;
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let white_noise = (random >> 8) as f32 / 16_777_215.0 * 2.0 - 1.0;
        previous_noise = previous_noise * 0.42 + white_noise * 1.65;
        let spectrum_db = if has_live_spectrum {
            let position = t * (spectrum_data.len() - 1) as f32;
            let low = (position.floor() as usize).min(spectrum_data.len() - 1);
            let high = (low + 1).min(spectrum_data.len() - 1);
            let value =
                spectrum_data[low] + (spectrum_data[high] - spectrum_data[low]) * position.fract();
            -12.0 + value.clamp(0.0, 1.0).powf(0.72) * 9.0
        } else {
            baseline_db + previous_noise
        };
        let y = y_for(spectrum_db);
        let x = LEFT + t * (right - LEFT);
        if sample == 0 {
            spectrum.push_str(&format!("M{LEFT:.1},{bottom:.1} L{x:.1},{y:.1}"));
        } else {
            spectrum.push_str(&format!(" L{x:.1},{y:.1}"));
        }
    }
    spectrum.push_str(&format!(" L{right:.1},{bottom:.1} Z"));
    let mut grid = String::new();
    for db in [-12.0_f32, -6.0, 0.0, 6.0, 12.0] {
        let y = y_for(db);
        grid.push_str(&format!("<path d=\"M{LEFT},{y:.1} H{right}\" stroke=\"#39364D\" stroke-width=\".7\"/><text x=\"9\" y=\"{:.1}\" fill=\"#AAA7C0\" font-size=\"8\">{db:+.0}</text>", y + 2.6));
    }
    for frequency in [
        20.0_f32, 50.0, 100.0, 200.0, 500.0, 1_000.0, 2_000.0, 5_000.0, 10_000.0, 20_000.0,
    ] {
        let x = x_for(frequency);
        grid.push_str(&format!("<path d=\"M{x:.1},{TOP} V{bottom}\" stroke=\"#302D42\" stroke-width=\".6\"/><text x=\"{:.1}\" y=\"{labels_y}\" fill=\"#AAA7C0\" font-size=\"8\" text-anchor=\"middle\">{}</text>", x, if frequency >= 1_000.0 { format!("{}k", (frequency / 1_000.0) as u32) } else { format!("{}", frequency as u32) }));
    }
    let graph_background = include_str!("../../../resources/mixer/eq_plot_background.svg")
        .split_once('>')
        .map(|(_, content)| content)
        .and_then(|content| content.split_once("</svg>").map(|(content, _)| content))
        .unwrap_or("");
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\"><defs><linearGradient id=\"spectrum\" x1=\"0\" x2=\"1\" y1=\"0\" y2=\"0\"><stop offset=\"0\" stop-color=\"#B450D8\" stop-opacity=\".34\"/><stop offset=\".48\" stop-color=\"#429FD6\" stop-opacity=\".28\"/><stop offset=\"1\" stop-color=\"#3E68AB\" stop-opacity=\".22\"/></linearGradient><linearGradient id=\"eqline\" x1=\"0\" x2=\"1\"><stop offset=\"0\" stop-color=\"#DB67D6\"/><stop offset=\".5\" stop-color=\"#72D1D7\"/><stop offset=\"1\" stop-color=\"#F1B655\"/></linearGradient><linearGradient id=\"eqarea\" x1=\"0\" x2=\"1\"><stop offset=\"0\" stop-color=\"#D95FE0\" stop-opacity=\".22\"/><stop offset=\".52\" stop-color=\"#48B4DE\" stop-opacity=\".16\"/><stop offset=\"1\" stop-color=\"#F1A94E\" stop-opacity=\".2\"/></linearGradient></defs><svg x=\"{LEFT:.1}\" y=\"{TOP:.1}\" width=\"{:.1}\" height=\"{:.1}\" viewBox=\"0 0 320 180\" preserveAspectRatio=\"none\">{graph_background}</svg>{grid}<path d=\"{spectrum}\" fill=\"url(#spectrum)\"/><path d=\"{response_fill}\" fill=\"url(#eqarea)\"/><path d=\"{path}\" fill=\"none\" stroke=\"url(#eqline)\" stroke-width=\"2.4\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>{nodes}</svg>",
        right - LEFT,
        bottom - TOP,
    )
}
