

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
