

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_snapped_beat_follows_signature_segments() {
        let events = [(0.0, 4, 4), (8.0, 3, 4), (16.0, 6, 8)];
        assert_eq!(bar_snapped_beat(&events, 0.0), 0.0);
        assert_eq!(bar_snapped_beat(&events, 5.0), 4.0);
        assert_eq!(bar_snapped_beat(&events, 10.5), 8.0);
        assert_eq!(bar_snapped_beat(&events, 12.0), 11.0);
        assert_eq!(bar_snapped_beat(&events, 20.0), 19.0);
        // Before the first event the implicit 4/4 segment applies.
        assert_eq!(bar_snapped_beat(&[(8.0, 3, 4)], 5.0), 4.0);
        assert_eq!(bar_snapped_beat(&[], 5.0), 4.0);
    }

    fn tempo_events_of(core: &HirariCore) -> Vec<(f64, f64, bool)> {
        parse_tempo_events(&core.get_tempo_events())
    }

    // The harness tests below assert the buttons paint (find_button)
    // and then call the same `apply_*` free functions the buttons'
    // on_press closures delegate to, with the app's own states: a
    // physical centre-click errors with "missing retained layout
    // node" after tempo-map mutations grow the undo-history card
    // (view.rs harness precedent), while the delegated logic under
    // test is identical.

    #[test]
    fn tempo_step_nudges_selected_event_preserving_ramp() {
        let events = [(0.0, 120.0, false), (4.0, 90.0, true)];
        // Selected event: beat/ramp preserved, only bpm moves.
        assert_eq!(
            tempo_step(&events, 1, 100.0, 1.0),
            TempoStep::Event {
                beat: 4.0,
                bpm: 91.0,
                ramp: true
            }
        );
        assert_eq!(
            tempo_step(&events, 0, 100.0, -1.0),
            TempoStep::Event {
                beat: 0.0,
                bpm: 119.0,
                ramp: false
            }
        );
        // Clamp at the engine range instead of overshooting.
        assert_eq!(
            tempo_step(&[(0.0, 300.0, false)], 0, 100.0, 1.0),
            TempoStep::Event {
                beat: 0.0,
                bpm: 300.0,
                ramp: false
            }
        );
        assert_eq!(
            tempo_step(&[(0.0, 20.0, true)], 0, 100.0, -1.0),
            TempoStep::Event {
                beat: 0.0,
                bpm: 20.0,
                ramp: true
            }
        );
    }

    #[test]
    fn tempo_step_without_selection_falls_back_to_base_tempo() {
        // Empty map and stale index both mean "no selection".
        assert_eq!(tempo_step(&[], 0, 120.0, 1.0), TempoStep::BaseTempo(121.0));
        assert_eq!(
            tempo_step(&[(0.0, 120.0, false)], 7, 120.0, -1.0),
            TempoStep::BaseTempo(119.0)
        );
        assert_eq!(tempo_step(&[], 0, 300.0, 1.0), TempoStep::BaseTempo(300.0));
    }

    #[test]
    fn ramp_toggle_flips_selected_event_or_primes_next() {
        let events = [(0.0, 120.0, false), (4.0, 90.0, true)];
        // Selected STEP event flips to RAMP in place (beat/bpm kept).
        assert_eq!(
            ramp_toggle(&events, 0, true),
            RampToggle::FlipEvent {
                beat: 0.0,
                bpm: 120.0,
                ramp: true
            }
        );
        // Selected RAMP event flips to STEP.
        assert_eq!(
            ramp_toggle(&events, 1, false),
            RampToggle::FlipEvent {
                beat: 4.0,
                bpm: 90.0,
                ramp: false
            }
        );
        // No selection: only the new-event priming mode toggles.
        assert_eq!(ramp_toggle(&[], 0, true), RampToggle::PrimeNext(false));
        assert_eq!(ramp_toggle(&[], 0, false), RampToggle::PrimeNext(true));
        assert_eq!(ramp_toggle(&events, 9, true), RampToggle::PrimeNext(false));
    }

    #[test]
    fn stepped_signature_clamps_cycles_and_finds_row_events() {
        assert_eq!(stepped_signature(3, 4, SignatureStep::NumUp), (4, 4));
        assert_eq!(
            stepped_signature(1, 8, SignatureStep::NumDown),
            (1, 8),
            "numerator clamps at 1"
        );
        assert_eq!(
            stepped_signature(32, 8, SignatureStep::NumUp),
            (32, 8),
            "numerator clamps at 32"
        );
        assert_eq!(stepped_signature(6, 8, SignatureStep::DenCycle), (6, 16));
        assert_eq!(
            stepped_signature(6, 32, SignatureStep::DenCycle),
            (6, 1),
            "denominator cycle wraps 32 -> 1"
        );
        let events = [(0.0, 4, 4), (8.0, 3, 4), (16.0, 6, 8)];
        assert_eq!(signature_event_at(&events, 8.0), Some((3, 4)));
        assert_eq!(signature_event_at(&events, 9.0), None);
        // Strip highlight: the last event at or before the playhead.
        assert_eq!(active_signature_index(&events, 0.0), Some(0));
        assert_eq!(active_signature_index(&events, 12.0), Some(1));
        assert_eq!(active_signature_index(&events, 99.0), Some(2));
        assert_eq!(active_signature_index(&[], 0.0), None);
        assert_eq!(
            active_signature_index(&[(8.0, 3, 4)], 0.0),
            None,
            "no event at/before the playhead yet"
        );
    }

    #[test]
    fn selected_tempo_event_bpm_nudge_only_changes_that_event() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_tempo_event(40.0, 120.0, false));
        assert!(core.set_tempo_event(44.0, 90.0, true));
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let events_before = tempo_events_of(&core);
        let target = events_before
            .iter()
            .position(|(beat, _, _)| (*beat - 44.0).abs() < 1.0e-6)
            .expect("seeded 44-beat event must exist");
        app.tempo_event_selected.set(target as u32);
        let base_before = core.get_tempo();
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        assert!(
            harness.find_button("BPM+").is_some(),
            "BPM+ button must paint"
        );
        apply_tempo_step(
            &core,
            &harness.app().tempo_event_selected,
            &harness.app().tempo,
            1.0,
            &harness.app().status,
        );
        let events_after = tempo_events_of(&core);
        assert_eq!(events_after.len(), events_before.len());
        for (before, after) in events_before.iter().zip(events_after.iter()) {
            if (before.0 - 44.0).abs() < 1.0e-6 {
                assert_eq!(*after, (44.0, 91.0, true), "selected event nudged +1 BPM");
            } else {
                assert_eq!(after, before, "every other event untouched");
            }
        }
        assert_eq!(
            core.get_tempo(),
            base_before,
            "selected-event nudge must not move the base tempo"
        );
        assert_eq!(harness.app().status.get(), "TEMPO 91.0 BPM @ 44.00 BEATS");

        // BPM- walks the same selected event back down.
        assert!(
            harness.find_button("BPM-").is_some(),
            "BPM- button must repaint"
        );
        apply_tempo_step(
            &core,
            &harness.app().tempo_event_selected,
            &harness.app().tempo,
            -1.0,
            &harness.app().status,
        );
        let target_event = tempo_events_of(&core)
            .into_iter()
            .find(|(beat, _, _)| (*beat - 44.0).abs() < 1.0e-6)
            .expect("44-beat event still exists");
        assert_eq!(target_event, (44.0, 90.0, true));
        assert_eq!(core.get_tempo(), base_before);
    }

    #[test]
    fn ramp_toggle_flips_selected_event_in_place() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_tempo_event(40.0, 120.0, false));
        assert!(core.set_tempo_event(44.0, 90.0, true));
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let events_before = tempo_events_of(&core);
        let target = events_before
            .iter()
            .position(|(beat, _, _)| (*beat - 44.0).abs() < 1.0e-6)
            .expect("seeded 44-beat event must exist");
        let step_target = events_before
            .iter()
            .position(|(beat, _, _)| (*beat - 40.0).abs() < 1.0e-6)
            .expect("seeded 40-beat event must exist");
        // Start selected on the STEP event: the toggle must paint
        // STEP ON even though new-event priming defaults to RAMP, so
        // the label provably reflects the selected event.
        app.tempo_event_selected.set(step_target as u32);
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("STEP ON").is_some(),
            "ramp toggle must paint the selected STEP event's mode"
        );
        harness.app().tempo_event_selected.set(target as u32);
        apply_ramp_toggle(
            &core,
            &harness.app().tempo_event_selected,
            &harness.app().tempo_event_ramp,
            &harness.app().status,
        );
        let events_after = tempo_events_of(&core);
        assert_eq!(events_after.len(), events_before.len());
        for (before, after) in events_before.iter().zip(events_after.iter()) {
            if (before.0 - 44.0).abs() < 1.0e-6 {
                assert_eq!(
                    *after,
                    (44.0, 90.0, false),
                    "selected event flipped RAMP -> STEP, beat/bpm kept"
                );
            } else {
                assert_eq!(after, before, "every other event untouched");
            }
        }
        assert_eq!(
            harness.app().status.get(),
            "TEMPO 90.0 BPM @ 44.00 BEATS STEP"
        );

        // Pressing again flips it back to RAMP.
        apply_ramp_toggle(
            &core,
            &harness.app().tempo_event_selected,
            &harness.app().tempo_event_ramp,
            &harness.app().status,
        );
        let target_event = tempo_events_of(&core)
            .into_iter()
            .find(|(beat, _, _)| (*beat - 44.0).abs() < 1.0e-6)
            .expect("44-beat event still exists");
        assert_eq!(target_event, (44.0, 90.0, true));
        // Both presses flipped the selected event in place; the
        // new-event priming mode was never touched.
        assert!(harness.app().tempo_event_ramp.get());
    }

    #[test]
    fn signature_strip_rows_select_step_and_delete_at_their_beat() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_time_signature_event(8.0, 3, 4));
        assert!(core.set_time_signature_event(16.0, 6, 8));
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        // All strip rows paint (select label + per-row steppers).
        for label in ["TS 6/8 @ 16.0", "NUM+@16.0", "DEN@8.0", "DEL@8.0"] {
            assert!(
                harness.find_button(label).is_some(),
                "signature strip control {label} must paint"
            );
        }
        // Selecting a strip row moves the playhead context to its beat.
        apply_signature_select(
            Some(&core),
            &harness.app().playhead_beats,
            &harness.app().status,
            16.0,
            6,
            8,
        );
        assert_eq!(harness.app().playhead_beats.get(), 16.0);

        // The row's own NUM+ acts at 16 exactly, leaving 8 untouched.
        apply_signature_step(&core, 16.0, SignatureStep::NumUp, &harness.app().status);
        let signatures = valid_time_signatures(&core.get_time_signature_events());
        assert_eq!(signature_event_at(&signatures, 16.0), Some((7, 8)));
        assert_eq!(signature_event_at(&signatures, 8.0), Some((3, 4)));

        // The other row's DEN cycles at 8; 16 is untouched by it.
        apply_signature_step(&core, 8.0, SignatureStep::DenCycle, &harness.app().status);
        let signatures = valid_time_signatures(&core.get_time_signature_events());
        assert_eq!(signature_event_at(&signatures, 8.0), Some((3, 8)));
        assert_eq!(signature_event_at(&signatures, 16.0), Some((7, 8)));

        // Row DEL removes only that row's event.
        remove_signature_at_beat(&core, 8.0, &harness.app().status);
        let signatures = valid_time_signatures(&core.get_time_signature_events());
        assert_eq!(signature_event_at(&signatures, 8.0), None);
        assert_eq!(signature_event_at(&signatures, 16.0), Some((7, 8)));
        assert_eq!(harness.app().status.get(), "TS EVENT REMOVED @ 8.0");
    }

    #[test]
    fn parse_tempo_detection_reads_success_and_refusals() {
        // Real success shape from detect_region_tempo_json(apply: false).
        let detected = parse_tempo_detection(
            "{\"ok\":true,\"operation\":\"detect_region_tempo\",\"track_id\":1,\
             \"region_id\":2,\"bpm\":126.0,\"confidence\":0.84,\"applied\":false}",
        );
        assert_eq!(detected, Ok((126.0, 0.84)));
        // Refusal surfaces the core error code.
        assert_eq!(
            parse_tempo_detection("{\"ok\":false,\"code\":\"tempo_not_detected\"}"),
            Err("tempo_not_detected".to_owned())
        );
        // Missing fields / malformed JSON are errors, never a panic.
        assert!(parse_tempo_detection("{\"ok\":true,\"bpm\":126.0}").is_err());
        assert!(parse_tempo_detection("{\"ok\":true,\"confidence\":0.84}").is_err());
        assert!(parse_tempo_detection("not json").is_err());
        assert!(parse_tempo_detection("{\"ok\":false}").is_err());
    }

    #[test]
    fn tempo_detect_without_clip_says_so_in_status() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let _core = app.core.clone().expect("headless core must exist");
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        app.selected_clip.set(None);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        let button = harness
            .find_button("DETECT")
            .expect("tempo detect button must paint");
        // Rendering/polling may reselect a clip; clear again so the
        // no-clip branch is the one exercised.
        harness.app().selected_clip.set(None);
        assert!(harness.click_button(button).unwrap());
        assert_eq!(
            harness.app().status.get(),
            "NO CLIP SELECTED FOR TEMPO DETECT"
        );
    }

    #[test]
    fn key_cyclers_update_project_scale() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        // Normalize to C major first (the starter project loads as A minor).
        assert!(core.set_tonal_scale(0, 0));
        let applied: serde_json::Value =
            serde_json::from_str(&core.set_project_scale_diagnostic_json(0, 0)).unwrap();
        assert_eq!(applied["ok"], true);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        let button = harness
            .find_button("ROOT: C")
            .expect("key root cycler must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(core.tonal_root(), 1, "root cycler must advance C to C#");
        assert!(harness.find_button("ROOT: C♯").is_some());
        // C# major contains C# (61) but not D natural (62, relative 1).
        assert!(core.is_note_in_tonal_scale(61));
        assert!(!core.is_note_in_tonal_scale(62));

        let button = harness
            .find_button("SCALE: Major")
            .expect("key scale cycler must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(
            core.tonal_scale_type(),
            1,
            "scale cycler must advance to Minor"
        );
        assert!(harness.find_button("SCALE: Minor").is_some());
        assert!(harness.app().status.get().contains("KEY C♯ Minor"));
        // Engine mirror accepts the same values (persistence reads the
        // Core copy, loading applies both).
        let applied: serde_json::Value =
            serde_json::from_str(&core.set_project_scale_diagnostic_json(1, 1)).unwrap();
        assert_eq!(applied["ok"], true);
    }

    fn write_key_test_wav(path: &std::path::Path, sample_rate: u32, frames: u32, midi_notes: &[u32]) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 4);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 4).to_le_bytes());
        for i in 0..frames {
            let t = f64::from(i) / f64::from(sample_rate);
            let mut value = 0.0f64;
            for &midi in midi_notes {
                let frequency = 440.0 * 2.0f64.powf((midi as f64 - 69.0) / 12.0);
                value += (2.0 * std::f64::consts::PI * frequency * t).sin();
            }
            let sample = (value / midi_notes.len().max(1) as f64 * 0.4) as f32;
            let pcm = (sample.clamp(-1.0, 1.0) * 32_767.0) as i16;
            wav.extend_from_slice(&pcm.to_le_bytes());
            wav.extend_from_slice(&pcm.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("key fixture wav must be writable");
    }

    #[test]
    fn tempo_key_detect_applies_audio_key_and_reports_missing_clip() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        app.selected_clip.set(None);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let button = harness
            .find_button_by_action("tempo.key_detect")
            .expect("key detect button must paint");
        harness.app().selected_clip.set(None);
        assert!(harness.click_button(button).unwrap());
        assert_eq!(
            harness.app().status.get(),
            "NO CLIP SELECTED FOR KEY DETECT"
        );

        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-ui-region-key-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_key_test_wav(&path, 48_000, 72_000, &[60, 64, 67]);
        assert!(core.add_region(track, path.to_str().unwrap(), 0.0));
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout json");
        let region_id = layout
            .as_array()
            .and_then(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate["id"].as_u64() == Some(u64::from(track)))
            })
            .and_then(|track| track["regions"].as_array())
            .and_then(|regions| regions.first())
            .and_then(|region| region["id"].as_u64())
            .expect("region id") as i32;
        harness
            .app()
            .selected_clip
            .set(Some((track, region_id)));
        let button = harness
            .find_button_by_action("tempo.key_detect")
            .expect("key detect button must repaint");
        assert!(harness.click_button(button).unwrap());
        let status = harness.app().status.get();
        assert!(status.starts_with("KEY DETECTED C Major"), "{status}");
        assert_eq!(core.tonal_root(), 0);
        assert_eq!(core.tonal_scale_type(), 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn key_signature_label_derives_from_the_cycler_state() {
        assert_eq!(key_signature_label(0, 0), "none");
        assert_eq!(key_signature_label(9, 1), "none");
        assert_eq!(key_signature_label(3, 0), "3b");
        assert_eq!(key_signature_label(0, 1), "3b");
        assert_eq!(key_signature_label(2, 0), "2#");
        assert_eq!(key_signature_label(1, 1), "4#");
    }

    #[test]
    fn tap_tempo_two_taps_reports_tapped_bpm() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let _core = app.core.clone().expect("headless core must exist");
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let tap = harness
            .find_button("TAP TEMPO")
            .expect("tap tempo button must paint");
        assert!(harness.click_button(tap).unwrap());
        assert_eq!(harness.app().status.get(), "TAP TEMPO: TAP AGAIN");
        // Tap-tempo rejects intervals outside 0.2..=3.0s, so space the
        // second tap like a human beat (~0.3s => ~200 BPM).
        std::thread::sleep(std::time::Duration::from_millis(300));
        // Second tap through the same handler the button delegates to:
        // after the first tap the signature strip repaints and the
        // harness centre-click resolves against a stale retained layout
        // (AmeUI #118; the F7 sibling tests use the same pattern).
        let app = harness.app();
        apply_tap_tempo(&app.tempo_taps, &app.core, &app.status);
        let status = harness.app().status.get();
        assert!(
            status.starts_with("TAP TEMPO: ") && status.ends_with(" BPM"),
            "two taps must report the tapped tempo: {status}"
        );
        assert!(!status.contains("FAILED"), "tap must succeed: {status}");
    }

    #[test]
    fn previews_tempo_card_key_cyclers() {
        let Ok(output) = std::env::var("HIRARI_KEY_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_tonal_scale(9, 1));
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(harness.find_button("ROOT: A").is_some());
        assert!(harness.find_button("SCALE: Minor").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn previews_tempo_card_with_project_signature() {
        let Ok(output) = std::env::var("HIRARI_TEMPO_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_time_signature_event(0.0, 3, 4));
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("NUM+").is_some(),
            "signature steppers must paint"
        );
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn previews_ruler_with_project_signature() {
        let Ok(output) = std::env::var("HIRARI_RULER_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_time_signature_event(0.0, 3, 4));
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
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }
}
