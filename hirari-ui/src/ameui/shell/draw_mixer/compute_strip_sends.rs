

/// Per-track send gains/taps for the A/B slots. Shared by the desk paint
/// and the PRE/POST chip toggle in `mixer_pointer`, so the label drawn
/// and the value flipped are the same read.
pub(in crate::ameui) fn compute_strip_sends(
    tracks: &[crate::ui_shared::arrange_model::ArrangeTrack],
    core: Option<&std::rc::Rc<HirariCore>>,
) -> Vec<StripSendSummary> {
    let aux_dests = aux_send_dest_ids(tracks);
    if aux_dests.is_empty() {
        return Vec::new();
    }
    let routes = core
        .and_then(|core| serde_json::from_str::<serde_json::Value>(&core.audio_routes_json()).ok())
        .and_then(|routes| routes.as_array().cloned())
        .unwrap_or_default();
    tracks
        .iter()
        .map(|track| StripSendSummary {
            track_id: track.id,
            gains: aux_dests
                .iter()
                .map(|dest_id| {
                    routes
                        .iter()
                        .find(|route| {
                            route.get("send").and_then(serde_json::Value::as_bool) == Some(true)
                                && route.get("source_id").and_then(serde_json::Value::as_u64)
                                    == Some(u64::from(track.id))
                                && route
                                    .get("destination_id")
                                    .and_then(serde_json::Value::as_u64)
                                    == Some(u64::from(*dest_id))
                        })
                        .map_or((0.0, false), |route| {
                            (
                                route
                                    .get("gain")
                                    .and_then(serde_json::Value::as_f64)
                                    .unwrap_or(0.0)
                                    .clamp(0.0, 1.0) as f32,
                                route
                                    .get("pre_fader")
                                    .and_then(serde_json::Value::as_bool)
                                    .unwrap_or(false),
                            )
                        })
                })
                .chain(std::iter::repeat((0.0, false)))
                .take(2)
                .collect::<Vec<(f32, bool)>>()
                .try_into()
                .unwrap_or_default(),
        })
        .collect()
}

/// EQ thumbnails for the whole desk in one batch read (REQ-669): the poll
/// thread does not run in headless capture, and one graph-locked snapshot
/// per repaint replaces one locked call per track/parameter.
pub(in crate::ameui) fn compute_strip_eqs(
    tracks: &[crate::ui_shared::arrange_model::ArrangeTrack],
    core: Option<&std::rc::Rc<HirariCore>>,
) -> Vec<StripEqSummary> {
    let eq_type = hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
    let Some(core) = core else {
        return Vec::new();
    };
    let snapshot = crate::ameui::cards::mixer_strips::parse_plugin_parameter_snapshot(
        &core.plugin_parameters_snapshot_json(),
    );
    tracks
        .iter()
        .filter_map(|track| {
            let eq_slot = track
                .plugin_types
                .iter()
                .position(|plugin_type| *plugin_type == eq_type)?;
            let entry = snapshot.iter().find(|entry| entry.track_id == track.id)?;
            let plugin = entry
                .plugins
                .iter()
                .find(|plugin| plugin.index as usize == eq_slot)?;
            let mut parameters = [0.0_f32; 20];
            for (id, value) in parameters.iter_mut().enumerate() {
                *value = plugin
                    .parameters
                    .get(id)
                    .copied()
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
            }
            let gain_reduction = entry
                .plugins
                .iter()
                .map(|plugin| {
                    if plugin.gr.is_finite() && plugin.gr > 0.0 {
                        plugin.gr
                    } else {
                        1.0
                    }
                })
                .fold(1.0_f32, f32::min);
            Some(StripEqSummary {
                track_id: track.id,
                plugin_index: eq_slot as u32,
                bypassed: plugin.bypassed,
                parameters,
                gain_reduction,
            })
        })
        .collect()
}

/// Draws the strip's analytic EQ response as a mini curve. Same math as the
/// audio thread's biquads, so the thumbnail cannot disagree with the DSP.
fn draw_eq_thumbnail(
    scene: &mut vello::Scene,
    summary: &StripEqSummary,
    x: f64,
    y: f64,
    strip_width: f64,
    scale_x: f64,
    sample_rate: f64,
) {
    use hirari_core_bridge::parametric_eq as eq;
    let height = 22.0 * scale_x.min(1.4);
    let width = strip_width - 6.0 * scale_x;
    if width < 18.0 {
        return;
    }
    // ±12 dB frame rails.
    let top = y;
    let bottom = y + height;
    let rail = Color::from_rgba8(122, 116, 160, 60);
    let grid = Stroke::new(0.5);
    scene.stroke(
        &grid,
        Affine::IDENTITY,
        rail,
        None,
        &Line::new((x, top), (x + width, top)),
    );
    scene.stroke(
        &grid,
        Affine::IDENTITY,
        rail,
        None,
        &Line::new((x, bottom), (x + width, bottom)),
    );
    scene.stroke(
        &Stroke::new(0.4).with_dashes(0.0, &[2.0, 3.0]),
        Affine::IDENTITY,
        rail,
        None,
        &Line::new((x, (top + bottom) * 0.5), (x + width, (top + bottom) * 0.5)),
    );
    let mut path = vello::kurbo::BezPath::new();
    let samples = 40;
    for sample in 0..=samples {
        let t = sample as f64 / samples as f64;
        let frequency = 10f64.powf(
            eq::FREQ_MIN.log10() as f64
                + t * (eq::FREQ_MAX.log10() as f64 - eq::FREQ_MIN.log10() as f64),
        );
        let gain_db = eq::magnitude_response_db(sample_rate, &summary.parameters, frequency);
        let px = x + t * width;
        let py =
            (top + bottom) * 0.5 - (gain_db.clamp(-12.0, 12.0) as f64) / 12.0 * (height * 0.42);
        if sample == 0 {
            path.move_to((px, py));
        } else {
            path.line_to((px, py));
        }
    }
    // Band nodes: the same log-x / linear-y mapping the drag hit test
    // uses, so what you can grab is exactly what you can see.
    for band in 0..4 {
        let base = 2 + band * 4;
        let frequency =
            eq::from_normalized_parameter(base + 1, summary.parameters[base + 1]).unwrap_or(100.0);
        let gain_db =
            eq::from_normalized_parameter(base + 2, summary.parameters[base + 2]).unwrap_or(0.0);
        let t = ((f64::from(frequency.clamp(eq::FREQ_MIN, eq::FREQ_MAX)).log10()
            - f64::from(eq::FREQ_MIN).log10())
            / (f64::from(eq::FREQ_MAX).log10() - f64::from(eq::FREQ_MIN).log10()))
        .clamp(0.0, 1.0);
        let node_x = x + t * width;
        let node_y =
            (top + bottom) * 0.5 - (gain_db.clamp(-12.0, 12.0) as f64) / 12.0 * (height * 0.42);
        let node = vello::kurbo::Circle::new((node_x, node_y), 2.3);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(234, 233, 245, 235),
            None,
            &node,
        );
    }
    let curve_color = Color::from_rgba8(150, 214, 190, 230);
    scene.stroke(
        &Stroke::new(1.1),
        Affine::IDENTITY,
        curve_color,
        None,
        &path,
    );
    // Closed fill under the curve, very faint, to read as a region not a wire.
    let mut fill_path = path.clone();
    fill_path.line_to((x + width, bottom));
    fill_path.line_to((x, bottom));
    fill_path.close_path();
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(150, 214, 190, 22),
        None,
        &fill_path,
    );
}

/// Pointer handling for the mixer strips' EQ thumbnails: the mini curve is
/// a direct-manipulation surface like the big dock. The thumbnail rect is
/// derived from the same strip constants the paint uses, the nearest node
/// wins on grab (a grab on an idle HPF/LPF puts it into circuit, exactly
/// like the dock), and double-click resets the grabbed target.
impl HirariAmeApp {
    /// Mixer header presses: SHOW HIDDEN toggles visibility
    /// persist-first (the mirror cell and the column mirror move only
    /// on store success); CENTER SELECTED requests the centering
    /// offset for the selected track's strip, reporting through the
    /// status line — including when the selection is hidden-filtered,
    /// which never silently unhides it.
    /// Strip-width stepper press: persist-first store of the clamped
    /// next percent, then report the stored width on the status line.
    fn adjust_mixer_strip_width_by(&mut self, delta_percent: i32) {
        let cell = self.mixer_strip_width_percent.clone();
        let status = self.status.clone();
        if adjust_mixer_strip_width_persist_first(&cell, &status, delta_percent, |next| {
            crate::ui_shared::preferences::store_mixer_strip_width_percent(next).is_ok()
        }) {
            self.status
                .set(format!("MIXER STRIP WIDTH {}%", cell.get()));
        }
    }

    /// Actual mixer panel width in px: the width of the framework
    /// HorizontalScrollView viewport in `scrollable_mixer_view`
    /// (cards/mixer_strips), which is what CENTER SELECTED must
    /// measure visible strips against. On the MIXER desk page that
    /// panel is the full window width (`mixer_desk_view(viewport_width)`
    /// in view.rs). On the ARRANGE screen it is the narrower dock
    /// channel column: the desk center+inspector widths come from
    /// the shared `arrange_desk_widths` helper, then the shared
    /// `mixer_dock_split` (single source with the paint in view.rs —
    /// round-36 P3 dedup). The paint's canvas bounds cannot supply
    /// this: they are the (possibly wider) canvas content frame, not
    /// the HSV viewport.
    fn mixer_panel_width(&self) -> f64 {
        if self.workspace_screen.get() == "MIXER" {
            return f64::from(self.viewport_width.get());
        }
        let (_, center_width, inspector_width) = self.arrange_desk_widths();
        let mixer_width = center_width + inspector_width + 8;
        f64::from(Self::mixer_dock_split(mixer_width).1)
    }

    pub(in crate::ameui) fn on_mixer_header_action(&mut self, action: MixerHeaderAction) {
        // Keep the column mirror authoritative even if a press lands
        // before the next paint republishes it.
        set_mixer_show_hidden_mirror(self.mixer_show_hidden.get());
        match action {
            MixerHeaderAction::ToggleShowHidden => {
                let cell = self.mixer_show_hidden.clone();
                let status = self.status.clone();
                if toggle_mixer_show_hidden_persist_first(&cell, &status, |next| {
                    crate::ui_shared::preferences::store_mixer_show_hidden(next).is_ok()
                }) {
                    let on = cell.get();
                    set_mixer_show_hidden_mirror(on);
                    self.status.set(
                        if on {
                            "MIXER SHOW HIDDEN ON"
                        } else {
                            "MIXER SHOW HIDDEN OFF"
                        }
                        .to_owned(),
                    );
                }
            }
            MixerHeaderAction::CenterSelected => {
                let tracks = self.tracks.get();
                let selected_id = self.piano_track.get();
                let selected = tracks
                    .iter()
                    .find(|track| selected_id != 0 && track.id == selected_id);
                let Some(selected) = selected else {
                    self.status.set("NO TRACK SELECTED".to_owned());
                    return;
                };
                if !mixer_track_visible(selected.hidden, self.mixer_show_hidden.get()) {
                    self.status
                        .set("SELECTED TRACK IS HIDDEN — TURN ON SHOW HIDDEN".to_owned());
                    return;
                }
                let columns = mixer_columns(&tracks);
                let Some(index) = columns
                    .iter()
                    .position(|(_, track)| track.id == selected_id)
                else {
                    self.status
                        .set("SELECTED TRACK IS HIDDEN — TURN ON SHOW HIDDEN".to_owned());
                    return;
                };
                // `mixer_canvas_scale_x` is the paint-published
                // effective scale (fit x user strip width), so the
                // logical viewport/content math below — and the
                // pixel conversion in `scrollable_mixer_view` —
                // stay correct at any custom width. The viewport is
                // the HSV panel width (`mixer_panel_width`), not the
                // window width: on the arrange dock the panel is the
                // narrower channel column, so measuring against the
                // window would report strips beyond the panel as
                // already visible and clamp the max offset too tight.
                let scale_x = f64::from(self.mixer_canvas_scale_x).clamp(0.001, 2.2);
                let viewport_logical = self.mixer_panel_width().max(1.0) / scale_x;
                let content_logical = columns.len() as f64 * MIXER_COLUMN_STRIDE + 144.0;
                let current = self.mixer_scroll_offset.get();
                let centered =
                    mixer_centered_offset(current, Some(index), viewport_logical, content_logical);
                // #121 caveat: `scroll_to` is value-change keyed
                // (the framework compares against its last_command
                // and exposes no offset getter), so re-centering to
                // the offset already stored would not re-fire after
                // a manual pan moved the real offset away. Nudge by
                // ~1px (1/scale_x logical units, away from the max
                // clamp) whenever the centered target equals the
                // stored one, so every CENTER press issues a fresh
                // command; the sub-pixel drift is clamped by the
                // framework and oscillates at the right edge.
                let next = if centered == current {
                    let delta = 1.0 / scale_x;
                    let max = mixer_max_scroll_offset(content_logical, viewport_logical);
                    if centered + delta <= max {
                        centered + delta
                    } else {
                        (centered - delta).max(0.0)
                    }
                } else {
                    centered
                };
                self.mixer_scroll_offset.set(next);
                self.status.set(if next == current {
                    format!(
                        "SELECTED STRIP ALREADY VISIBLE — {}",
                        selected.name.to_uppercase()
                    )
                } else {
                    format!("CENTERED SELECTED STRIP — {}", selected.name.to_uppercase())
                });
            }
            MixerHeaderAction::StripWidthMinus => {
                self.adjust_mixer_strip_width_by(-MIXER_STRIP_WIDTH_STEP_PERCENT);
            }
            MixerHeaderAction::StripWidthPlus => {
                self.adjust_mixer_strip_width_by(MIXER_STRIP_WIDTH_STEP_PERCENT);
            }
        }
    }

    pub(in crate::ameui) fn on_strip_eq_pointer(&mut self, event: CanvasPointerEvent) -> bool {
        use crate::ameui::shell::draw_eq::EqDockDrag;
        use hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
        use hirari_core_bridge::parametric_eq as eq;
        // Mixer header presses run here: on_mixer_pointer gives this
        // handler the first look at every press, and it is the
        // surface draw_mixer owns. A press on a header control acts
        // immediately. There is no scroll-offset press guard any
        // more: CENTER SELECTED pans through the framework
        // HorizontalScrollView (#121), whose paint shift carries
        // this canvas's bounds with the content, so event.x is
        // already in content space and the first press on a strip
        // lands on the strip under the pointer (see the
        // center-then-press test in this file's tests).
        if event.phase == CanvasPointerPhase::Down {
            if let Some(action) = mixer_header_action(event.x, event.y) {
                self.on_mixer_header_action(action);
                return true;
            }
        }
        let scale_x = f64::from(self.mixer_canvas_scale_x).clamp(0.001, 2.2);
        let core = self.core.clone();
        let tracks = self.tracks.get();
        let columns = mixer_columns(&tracks);
        // Channel assignment shares the fader math: strips advance 63
        // logical px per channel from a 2px panel inset.
        let logical_x = (event.x - 2.0).max(0.0) / scale_x;
        let active_track = self.strip_eq_drag.map(|drag| drag.track_id);
        let channel = if let Some(track_id) = active_track {
            columns
                .iter()
                .position(|(_, track)| track.id == track_id)
                .unwrap_or(usize::MAX)
        } else {
            (logical_x / 63.0).floor() as usize
        };
        let Some((_, track)) = columns.get(channel) else {
            if active_track.is_some()
                && matches!(
                    event.phase,
                    CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled
                )
            {
                self.strip_eq_drag = None;
                return true;
            }
            return active_track.is_some();
        };
        // Thumbnail geometry mirrors `draw_eq_thumbnail` in canvas
        // coordinates: (strip x + 2px pad) over a 54px-wide, 22px-high
        // window that sits 24px above the insert-chip row.
        let height = 22.0 * scale_x.min(1.4);
        let thumb_x = 2.0 + channel as f64 * 63.0 * scale_x + 2.0 * scale_x;
        let width = 54.0 * scale_x;
        let thumb_top = f64::from(self.mixer_canvas_height) - 98.0;
        let inside = (thumb_top..=thumb_top + height).contains(&event.y)
            && (thumb_x..=thumb_x + width).contains(&event.x);
        let Some(eq_slot) = track
            .plugin_types
            .iter()
            .position(|plugin_type| *plugin_type == PARAMETRIC_EQ_PLUGIN_TYPE)
        else {
            if active_track.is_some()
                && matches!(
                    event.phase,
                    CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled
                )
            {
                self.strip_eq_drag = None;
                return true;
            }
            return active_track.is_some();
        };
        // Missing engine (init-failed run): a press inside this
        // strip's EQ thumbnail is an edit gesture, so report on the
        // same feedback line a core refusal uses instead of
        // dead-clicking silently. Non-press phases, presses outside
        // the thumbnail, and bypassed strips are not edits here and
        // stay quiet; the press still falls through.
        let Some(core) = core else {
            if active_track.is_some()
                && matches!(
                    event.phase,
                    CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled
                )
            {
                self.strip_eq_drag = None;
                return true;
            }
            let bypassed = track.plugin_bypass.get(eq_slot).copied().unwrap_or(false);
            if event.phase == CanvasPointerPhase::Down && inside && !bypassed {
                self.note_eq_parameter_result(false);
            }
            return active_track.is_some();
        };
        let Some(summary) = compute_strip_eqs(&tracks, Some(&core))
            .into_iter()
            .find(|summary| summary.track_id == track.id)
        else {
            if active_track.is_some()
                && matches!(
                    event.phase,
                    CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled
                )
            {
                self.strip_eq_drag = None;
                return true;
            }
            return active_track.is_some();
        };
        let parameters = summary.parameters;
        let freq_at = |x: f64| -> f32 {
            let t = (((x - thumb_x) / width.max(1.0)).clamp(0.0, 1.0)) as f32;
            (10f64.powf(
                f64::from(eq::FREQ_MIN).log10()
                    + f64::from(t)
                        * (f64::from(eq::FREQ_MAX).log10() - f64::from(eq::FREQ_MIN).log10()),
            ) as f32) as f32
        };
        let gain_at = |y: f64| -> f32 {
            (((thumb_top + height * 0.5 - y) / (height * 0.42).max(1.0)) * 12.0) as f32
        };
        let hpf_x = node_x_hp(&parameters, thumb_x, width);
        let lpf_x = node_x_lp(&parameters, thumb_x, width);
        match event.phase {
            CanvasPointerPhase::Enter | CanvasPointerPhase::Leave => false,
            CanvasPointerPhase::Down => {
                if !inside || summary.bypassed {
                    return false;
                }
                // Nearest node by x wins on grab (bands 0..3, then the
                // two filter handles).
                let distance = |target_x: f64| (event.x - target_x).abs();
                let mut best = eq_dock_target_x(&parameters, thumb_x, width, hpf_x, lpf_x, 0);
                for band in 1..4 {
                    let candidate =
                        eq_dock_target_x(&parameters, thumb_x, width, hpf_x, lpf_x, band);
                    if distance(candidate.0) < distance(best.0) {
                        best = candidate;
                    }
                }
                for candidate in [
                    eq_dock_target_x(&parameters, thumb_x, width, hpf_x, lpf_x, 4),
                    eq_dock_target_x(&parameters, thumb_x, width, hpf_x, lpf_x, 5),
                ] {
                    if distance(candidate.0) < distance(best.0) {
                        best = candidate;
                    }
                }
                let target = best.1;
                self.strip_eq_click = Some((target, std::time::Instant::now()));
                let (enabled_id, _) = match target {
                    EqDockTarget::HighPass if parameters[eq::ID_HPF_ENABLED] < 0.5 => {
                        (eq::ID_HPF_ENABLED, true)
                    }
                    EqDockTarget::LowPass if parameters[eq::ID_LPF_ENABLED] < 0.5 => {
                        (eq::ID_LPF_ENABLED, true)
                    }
                    _ => (usize::MAX, false),
                };
                if enabled_id != usize::MAX {
                    let ok =
                        core.set_plugin_parameter(track.id, eq_slot as u32, enabled_id as u32, 1.0);
                    self.note_eq_parameter_result(ok);
                }
                self.strip_eq_drag = Some(EqDockDrag {
                    track_id: track.id,
                    plugin_index: eq_slot as u32,
                    target,
                });
                true
            }
            CanvasPointerPhase::Moved => {
                let Some(drag) = self.strip_eq_drag else {
                    return false;
                };
                if drag.track_id != track.id {
                    return true;
                }
                let frequency = freq_at(event.x);
                match drag.target {
                    EqDockTarget::Band(band) => {
                        let base = 2 + band as usize * 4;
                        let gain = gain_at(event.y);
                        if let Some(normalized) = eq::to_normalized_parameter(base + 1, frequency) {
                            let ok = core.set_plugin_parameter(
                                drag.track_id,
                                drag.plugin_index,
                                (base + 1) as u32,
                                normalized,
                            );
                            self.note_eq_parameter_result(ok);
                        }
                        if let Some(normalized) = eq::to_normalized_parameter(base + 2, gain) {
                            let ok = core.set_plugin_parameter(
                                drag.track_id,
                                drag.plugin_index,
                                (base + 2) as u32,
                                normalized,
                            );
                            self.note_eq_parameter_result(ok);
                        }
                    }
                    EqDockTarget::HighPass => {
                        if let Some(normalized) =
                            eq::to_normalized_parameter(eq::ID_HPF_FREQ, frequency)
                        {
                            let ok = core.set_plugin_parameter(
                                drag.track_id,
                                drag.plugin_index,
                                eq::ID_HPF_FREQ as u32,
                                normalized,
                            );
                            self.note_eq_parameter_result(ok);
                        }
                    }
                    EqDockTarget::LowPass => {
                        if let Some(normalized) =
                            eq::to_normalized_parameter(eq::ID_LPF_FREQ, frequency)
                        {
                            let ok = core.set_plugin_parameter(
                                drag.track_id,
                                drag.plugin_index,
                                eq::ID_LPF_FREQ as u32,
                                normalized,
                            );
                            self.note_eq_parameter_result(ok);
                        }
                    }
                }
                true
            }
            CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled => {
                let Some(drag) = self.strip_eq_drag.take() else {
                    return false;
                };
                self.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                if let Some((_, landed)) =
                    eq_dock_parameters(Some(&core), &self.tracks.get(), drag.track_id)
                {
                    let (label, frequency, gain) = match drag.target {
                        EqDockTarget::Band(band) => {
                            let base = 2 + band as usize * 4;
                            (
                                format!("BAND {}", band + 1),
                                eq::from_normalized_parameter(base + 1, landed[base + 1])
                                    .unwrap_or(0.0),
                                eq::from_normalized_parameter(base + 2, landed[base + 2])
                                    .unwrap_or(0.0),
                            )
                        }
                        EqDockTarget::HighPass => (
                            "HIGH CUT".to_owned(),
                            eq::from_normalized_parameter(eq::ID_HPF_FREQ, landed[eq::ID_HPF_FREQ])
                                .unwrap_or(0.0),
                            0.0,
                        ),
                        EqDockTarget::LowPass => (
                            "LOW CUT".to_owned(),
                            eq::from_normalized_parameter(eq::ID_LPF_FREQ, landed[eq::ID_LPF_FREQ])
                                .unwrap_or(0.0),
                            0.0,
                        ),
                    };
                    self.status.set(format!(
                        "STRIP EQ {label} {} Hz {gain:+.1} dB",
                        if frequency >= 1_000.0 {
                            format!("{:.1}k", frequency / 1_000.0)
                        } else {
                            format!("{frequency:.0}")
                        }
                    ));
                }
                true
            }
        }
    }
}

/// Nearest-candidate helper shared by the strip's grab pass.
use crate::ameui::shell::draw_eq::{eq_dock_parameters, EqDockTarget};

fn eq_dock_target_x(
    parameters: &[f32; 20],
    thumb_x: f64,
    width: f64,
    hpf_x: f64,
    lpf_x: f64,
    band: usize,
) -> (f64, EqDockTarget) {
    use hirari_core_bridge::parametric_eq as eq;
    let node = |base: usize| -> f64 {
        let frequency =
            eq::from_normalized_parameter(base + 1, parameters[base + 1]).unwrap_or(100.0);
        thumb_x
            + ((f64::from(frequency.clamp(eq::FREQ_MIN, eq::FREQ_MAX)).log10()
                - f64::from(eq::FREQ_MIN).log10())
                / (f64::from(eq::FREQ_MAX).log10() - f64::from(eq::FREQ_MIN).log10()))
            .clamp(0.0, 1.0)
                * width
    };
    match band {
        0..=3 => (node(2 + band * 4), EqDockTarget::Band(band as u8)),
        4 => (hpf_x, EqDockTarget::HighPass),
        _ => (lpf_x, EqDockTarget::LowPass),
    }
}

fn node_x_hp(parameters: &[f32; 20], thumb_x: f64, width: f64) -> f64 {
    use hirari_core_bridge::parametric_eq as eq;
    let frequency =
        eq::from_normalized_parameter(eq::ID_HPF_FREQ, parameters[eq::ID_HPF_FREQ]).unwrap_or(40.0);
    thumb_x
        + ((f64::from(frequency.clamp(eq::FREQ_MIN, eq::FREQ_MAX)).log10()
            - f64::from(eq::FREQ_MIN).log10())
            / (f64::from(eq::FREQ_MAX).log10() - f64::from(eq::FREQ_MIN).log10()))
        .clamp(0.0, 1.0)
            * width
}

#[cfg(test)]
mod mixer_visibility_scroll_tests {
    include!("track.rs");
    include!("mixer_panel_width_is_dock_channel_on_arrange_and_viewport_on_desk.rs");
}

fn node_x_lp(parameters: &[f32; 20], thumb_x: f64, width: f64) -> f64 {
    use hirari_core_bridge::parametric_eq as eq;
    let frequency = eq::from_normalized_parameter(eq::ID_LPF_FREQ, parameters[eq::ID_LPF_FREQ])
        .unwrap_or(12_000.0);
    thumb_x
        + ((f64::from(frequency.clamp(eq::FREQ_MIN, eq::FREQ_MAX)).log10()
            - f64::from(eq::FREQ_MIN).log10())
            / (f64::from(eq::FREQ_MAX).log10() - f64::from(eq::FREQ_MIN).log10()))
        .clamp(0.0, 1.0)
            * width
}
