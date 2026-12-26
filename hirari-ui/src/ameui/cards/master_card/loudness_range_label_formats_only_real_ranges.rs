
    use super::*;

    #[test]
    fn loudness_range_label_formats_only_real_ranges() {
        assert_eq!(
            loudness_range_label(Some(8.26)).as_deref(),
            Some("LRA 8.3 LU")
        );
        assert_eq!(
            loudness_range_label(Some(0.0)).as_deref(),
            Some("LRA 0.0 LU")
        );
        assert_eq!(loudness_range_label(None), None);
        assert_eq!(loudness_range_label(Some(f32::NAN)), None);
        assert_eq!(loudness_range_label(Some(f32::INFINITY)), None);
        assert_eq!(loudness_range_label(Some(-1.0)), None);
        assert_eq!(loudness_range_label(Some(70.1)), None);
    }

    #[test]
    fn loudness_range_from_json_rejects_unavailable_and_null_ranges() {
        assert_eq!(
            loudness_range_from_json(
                r#"{"ok":true,"integrated_lufs":-14.0,"loudness_range_lu":12.34}"#
            ),
            Some(12.34)
        );
        // Present-but-null (insufficient live-meter history or silence).
        assert_eq!(
            loudness_range_from_json(
                r#"{"ok":true,"integrated_lufs":-70.0,"loudness_range_lu":null}"#
            ),
            None
        );
        // Unavailable engine and malformed payloads.
        assert_eq!(
            loudness_range_from_json(r#"{"ok":false,"code":"engine_unavailable"}"#),
            None
        );
        assert_eq!(loudness_range_from_json("not json"), None);
        assert_eq!(loudness_range_from_json(r#"{"ok":true}"#), None);
        assert_eq!(
            loudness_range_from_json(r#"{"ok":true,"loudness_range_lu":-3.0}"#),
            None
        );
    }

    #[test]
    fn loudness_json_reads_integrated_and_short_term_only_when_ok() {
        let payload = r#"{"ok":true,"integrated_lufs":-20.0,"short_term_lufs":-19.5,"loudness_range_lu":8.0}"#;
        assert_eq!(integrated_lufs_from_json(payload), Some(-20.0));
        assert_eq!(short_term_lufs_from_json(payload), Some(-19.5));
        // The gated silence floor parses (callers gate it out).
        assert_eq!(
            integrated_lufs_from_json(r#"{"ok":true,"integrated_lufs":-70.0}"#),
            Some(-70.0)
        );
        for helper in [
            integrated_lufs_from_json as fn(&str) -> Option<f32>,
            short_term_lufs_from_json,
        ] {
            assert_eq!(helper(r#"{"ok":false,"code":"engine_unavailable"}"#), None);
            assert_eq!(helper("not json"), None);
            assert_eq!(helper(r#"{"ok":true}"#), None);
        }
        assert_eq!(
            short_term_lufs_from_json(r#"{"ok":true,"short_term_lufs":null}"#),
            None
        );
        assert_eq!(
            integrated_lufs_from_json(r#"{"ok":true,"integrated_lufs":30.0}"#),
            None
        );
    }

    #[test]
    fn target_label_shows_target_against_measured_only() {
        let label =
            loudness_target_label(Some(LoudnessPreset::Streaming), Some(-20.0), Some(-19.5));
        assert!(
            label.contains("Target Streaming -14.0 LUFS · -1.0 dBTP"),
            "{label}"
        );
        // Delta follows the core report convention (integrated - target).
        assert!(label.contains("Δ -6.0 LU"), "{label}");
        assert!(label.contains("ST -19.5 LUFS"), "{label}");

        // No programme measured yet: dashes, never the -70 floor or
        // an invented delta.
        let label = loudness_target_label(Some(LoudnessPreset::EbuR128), None, None);
        assert!(
            label.contains("Target EBU R128 -23.0 LUFS · -1.0 dBTP"),
            "{label}"
        );
        assert!(label.contains("Δ — LU"), "{label}");
        assert!(label.contains("ST — LUFS"), "{label}");

        // No preset picked: the measured short-term still publishes.
        let label = loudness_target_label(None, None, Some(-19.5));
        assert!(label.contains("pick a loudness preset"), "{label}");
        assert!(label.contains("ST -19.5 LUFS"), "{label}");
        assert!(!label.contains("dBTP"), "{label}");
    }

    #[test]
    fn preset_button_labels_come_from_the_core_table() {
        assert_eq!(
            loudness_preset_button_label(LoudnessPreset::Streaming),
            "Streaming -14 · -1.0"
        );
        assert_eq!(
            loudness_preset_button_label(LoudnessPreset::EbuR128),
            "EBU R128 -23 · -1.0"
        );
        assert_eq!(
            loudness_preset_button_label(LoudnessPreset::AtscA85),
            "ATSC A/85 -24 · -2.0"
        );
        assert_eq!(
            loudness_preset_button_label(LoudnessPreset::JapaneseBroadcast),
            "Japanese Broadcast -24 · -1.0"
        );
    }

    #[test]
    fn cumulative_true_peak_from_json_distinguishes_present_absent_and_invalid() {
        // Present cumulative peak passes through as dBTP verbatim.
        match cumulative_true_peak_from_json(r#"{"ok":true,"cumulative_true_peak_dbtp":-2.0}"#) {
            MeasuredTruePeak::Db(peak_db) => {
                assert!((peak_db - (-2.0)).abs() < 1e-6, "got {peak_db}");
            }
            other => panic!("audible cumulative peak must parse to Db, got {other:?}"),
        }
        // The engine's no-programme floor is present-but-silent,
        // not missing: the integrated gate refuses programme
        // silence before any ceiling math applies.
        assert_eq!(
            cumulative_true_peak_from_json(r#"{"ok":true,"cumulative_true_peak_dbtp":-100.0}"#),
            MeasuredTruePeak::Silence
        );
        assert_eq!(
            cumulative_true_peak_from_json(r#"{"ok":true,"cumulative_true_peak_dbtp":-95.0}"#),
            MeasuredTruePeak::Silence
        );
        // Old JSON without the field, a null field, a non-ok
        // payload, and malformed JSON are all Missing: the preset
        // apply refuses rather than substituting the decayed
        // polled peak (declared fallback).
        for payload in [
            r#"{"ok":true,"integrated_lufs":-20.0}"#,
            r#"{"ok":true,"cumulative_true_peak_dbtp":null}"#,
            r#"{"ok":false,"code":"engine_unavailable","cumulative_true_peak_dbtp":-2.0}"#,
            "not json",
        ] {
            assert_eq!(
                cumulative_true_peak_from_json(payload),
                MeasuredTruePeak::Missing,
                "payload {payload}"
            );
        }
        // Present but out of physical range or non-numeric is
        // Invalid, never silently dropped to Silence/None.
        for payload in [
            r#"{"ok":true,"cumulative_true_peak_dbtp":999.0}"#,
            r#"{"ok":true,"cumulative_true_peak_dbtp":-101.0}"#,
            r#"{"ok":true,"cumulative_true_peak_dbtp":"loud"}"#,
        ] {
            assert_eq!(
                cumulative_true_peak_from_json(payload),
                MeasuredTruePeak::Invalid,
                "payload {payload}"
            );
        }
    }

    #[test]
    fn loudness_preset_apply_moves_master_gain_through_the_engine() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.set_master_gain(1.0));

                // Ceiling-bound: Streaming from -20 LUFS peaking at
                // -2 dBTP applies only +1 dB (to the -1 dBTP ceiling).
                let applied = apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                );
                assert!(applied, "preset apply must succeed");
                assert!(
                    (core.master_gain() - 1.122_018_4).abs() < 1e-4,
                    "engine gain must move: {}",
                    core.master_gain()
                );
                assert!((app.master_gain.get() - core.master_gain()).abs() < 1e-9);
                assert_eq!(selected_loudness_preset(), Some(LoudnessPreset::Streaming));
                assert!(
                    app.status.get().contains("Streaming"),
                    "{}",
                    app.status.get()
                );
                assert_eq!(app.transport_feedback.get(), None);

                // Turn-down path through the same handler.
                assert!(core.set_master_gain(1.0));
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::EbuR128,
                    Some(-14.0),
                    MeasuredTruePeak::Db(-5.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert!(
                    (core.master_gain() - 0.354_813_4).abs() < 1e-4,
                    "engine gain must move down: {}",
                    core.master_gain()
                );
                assert_eq!(selected_loudness_preset(), Some(LoudnessPreset::EbuR128));

                // No measured loudness: refuses, gain and the previous
                // selection stay untouched, refusal names the reason.
                let before = core.master_gain();
                assert!(!apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    None,
                    MeasuredTruePeak::Silence,
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), before);
                assert_eq!(selected_loudness_preset(), Some(LoudnessPreset::EbuR128));
                assert_eq!(app.status.get(), "LOUDNESS PRESET FAILED");
                assert!(
                    app.transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("no measured loudness")),
                    "{:?}",
                    app.transport_feedback.get()
                );
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_corrects_for_gain_change_since_measurement() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");

                // Measured at gain 1.0, then the master gain moves to
                // 1.5 with no new programme accumulated (the readings
                // below are the epoch readings). The pre-fix handler
                // scaled the *current* 1.5 by the stale -20 LUFS
                // delta and double-counted; the epoch-corrected
                // handler lands on the absolute gain the epoch
                // readings imply.
                assert!(core.set_master_gain(1.0));
                assert_eq!(
                    hirari_core_bridge::master_edit_host::master_gain_measurement_epoch(&core)
                        .map(|epoch| epoch.gain),
                    Some(1.0)
                );
                assert!(core.set_master_gain(1.5));
                assert_eq!(
                    hirari_core_bridge::master_edit_host::master_gain_measurement_epoch(&core)
                        .map(|epoch| epoch.gain),
                    Some(1.0),
                    "gain move must not re-base the measurement epoch"
                );
                let depth_before = core.undo_depth();
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                // Ceiling-bound from the epoch gain:
                // 1.0 * 10^(1/20) = 1.1220184 (the -1 dBTP ceiling
                // minus the epoch peak -2 dBTP), not the double-
                // counted 1.5 * 10^(1/20) = 1.683.
                assert!(
                    (core.master_gain() - 1.122_018_4).abs() < 1e-4,
                    "epoch-corrected gain must land on 1.1220184, got {}",
                    core.master_gain()
                );
                assert_eq!(core.undo_depth(), depth_before + 1);
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_repeat_clicks_converge_without_extra_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.set_master_gain(1.0));
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                let applied_gain = core.master_gain();
                assert!(
                    (applied_gain - 1.122_018_4).abs() < 1e-4,
                    "got {applied_gain}"
                );
                let depth_after_first = core.undo_depth();

                // Double-click with the same (still cumulative)
                // readings: corrected from the generation stamp the
                // delta/ceiling headroom is ~0, so the repeat click
                // succeeds as a no-op — same gain, no new undo.
                // (No fingerprint any more: the stamp never re-bases
                // on the gain change the first click itself made.)
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), applied_gain);
                assert_eq!(core.undo_depth(), depth_after_first);
                assert_eq!(app.transport_feedback.get(), None);

                // Later gain move, then a click re-reading the same
                // cumulative epoch readings: still corrected from
                // the stamp, landing back on the absolute
                // ceiling-correct gain. The removed fingerprint
                // branch took the current gain as epoch on any
                // readings change and double-counted here
                // (1.5 * 10^(1/20) ~= 1.683).
                assert!(core.set_master_gain(1.5));
                let depth_after_drag = core.undo_depth();
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert!(
                    (core.master_gain() - applied_gain).abs() < 1e-4,
                    "stamp-corrected repeat click must land on {applied_gain}, got {}",
                    core.master_gain()
                );
                assert_eq!(core.undo_depth(), depth_after_drag + 1);
                let reapplied_gain = core.master_gain();

                // And once more unchanged: tolerance no-op again.
                // Semantics-change note: the pre-redesign test's
                // "fresh readings taken at face value" sub-cases are
                // gone with the fingerprint — same-generation
                // readings are always stamp-corrected now; fresh
                // accumulation at a new gain is the declared
                // mixed-gain residual, not a face-value path.
                let depth_after_reapply = core.undo_depth();
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), reapplied_gain);
                assert_eq!(core.undo_depth(), depth_after_reapply);
                assert_eq!(selected_loudness_preset(), Some(LoudnessPreset::Streaming));
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_refuses_non_finite_true_peak() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.set_master_gain(1.0));
                let depth_before = core.undo_depth();

                // A non-finite peak must refuse with feedback, never
                // degrade to "no ceiling cap" and apply uncapped.
                assert!(!apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Invalid,
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), 1.0);
                assert_eq!(core.undo_depth(), depth_before);
                assert_eq!(selected_loudness_preset(), None);
                assert_eq!(app.status.get(), "LOUDNESS PRESET FAILED");
                assert!(
                    app.transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("non-finite true-peak")),
                    "{:?}",
                    app.transport_feedback.get()
                );
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_ceiling_uses_cumulative_peak_not_decayed_polled_peak() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.set_master_gain(1.0));

                // Pause-decay scenario (round-21 P2#2): the programme
                // peaked at -2 dBTP cumulatively, but the polled
                // decayed peak (×0.999/block) has since fallen to a
                // linear 0.01 (-40 dBTP). Hand-computed Streaming
                // (-14 LUFS target, -1 dBTP ceiling) from -20 LUFS at
                // epoch/current gain 1.0:
                //   cumulative -2 dBTP → ceiling cap +1 dB →
                //     gain 10^(1/20) = 1.1220184;
                //   decayed -40 dBTP → cap +39 dB, so the +6 dB
                //     loudness delta would apply uncapped → 1.9952623,
                //     overshooting the ceiling by 5 dB.
                let decayed_db = 20.0 * 0.01f32.log10();
                assert!(decayed_db < -39.0, "decayed fixture: {decayed_db}");
                let payload =
                    r#"{"ok":true,"integrated_lufs":-20.0,"cumulative_true_peak_dbtp":-2.0}"#;
                let integrated = integrated_lufs_from_json(payload);
                let cumulative = cumulative_true_peak_from_json(payload);
                assert_eq!(integrated, Some(-20.0));
                match cumulative {
                    MeasuredTruePeak::Db(peak_db) => {
                        assert!((peak_db - (-2.0)).abs() < 1e-6, "got {peak_db}");
                    }
                    other => panic!("expected cumulative Db(-2), got {other:?}"),
                }
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    integrated,
                    cumulative,
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert!(
                    (core.master_gain() - 1.122_018_4).abs() < 1e-4,
                    "ceiling must come from the cumulative -2 dBTP peak, got {}",
                    core.master_gain()
                );
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_refuses_when_cumulative_peak_missing_from_payload() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.set_master_gain(1.0));
                let depth_before = core.undo_depth();

                // Old JSON without the cumulative field (declared
                // fallback): integrated is still readable, but with
                // no cumulative peak there is no ceiling guarantee,
                // so the apply refuses without touching the gain —
                // the decayed polled peak is never substituted.
                let payload = r#"{"ok":true,"integrated_lufs":-20.0,"short_term_lufs":-19.5}"#;
                let integrated = integrated_lufs_from_json(payload);
                let cumulative = cumulative_true_peak_from_json(payload);
                assert_eq!(integrated, Some(-20.0));
                assert_eq!(cumulative, MeasuredTruePeak::Missing);
                assert!(!apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    integrated,
                    cumulative,
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), 1.0);
                assert_eq!(core.undo_depth(), depth_before);
                assert_eq!(selected_loudness_preset(), None);
                assert_eq!(app.status.get(), "LOUDNESS PRESET FAILED");
                assert!(
                    app.transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("no cumulative true-peak")),
                    "{:?}",
                    app.transport_feedback.get()
                );
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_refuses_when_measurement_gain_unknown() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                // No host-mediated gain change and no master-card
                // paint yet on this thread: the epoch is unknown, so
                // readings cannot be honestly corrected or trusted
                // at the current gain.
                assert_eq!(
                    hirari_core_bridge::master_edit_host::master_gain_measurement_epoch(&core),
                    None
                );
                let gain_before = core.master_gain();
                let depth_before = core.undo_depth();
                assert!(!apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), gain_before);
                assert_eq!(core.undo_depth(), depth_before);
                assert!(
                    app.transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("not measured at a known master gain")),
                    "{:?}",
                    app.transport_feedback.get()
                );

                // Recovery: a host-mediated gain move stamps the
                // pre-change gain as the epoch and the same readings
                // then apply (ceiling-bound from that epoch).
                assert!(core.set_master_gain(1.0));
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert!(
                    (core.master_gain() - 1.122_018_4).abs() < 1e-4,
                    "got {}",
                    core.master_gain()
                );
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_refuses_another_cores_epoch_stamp() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core_a = app.core.clone().expect("headless core must exist");
                // Stamp core A's epoch only.
                assert!(core_a.set_master_gain(1.0));
                assert!(
                    hirari_core_bridge::master_edit_host::master_gain_measurement_epoch(&core_a)
                        .is_some()
                );

                // A second, independent core (kept alive alongside A)
                // must refuse: A's stamp is not B's epoch.
                let core_b =
                    HirariCore::new_offline().expect("second offline core must initialize");
                let gain_b_before = core_b.master_gain();
                let depth_b_before = core_b.undo_depth();
                assert!(!apply_loudness_preset(
                    &core_b,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core_b.master_gain(), gain_b_before);
                assert_eq!(core_b.undo_depth(), depth_b_before);
                assert_eq!(selected_loudness_preset(), None);
                assert!(
                    app.transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("not measured at a known master gain")),
                    "{:?}",
                    app.transport_feedback.get()
                );

                // Recovery for B: a host-mediated gain move stamps
                // B's own pre-change gain and the same readings apply.
                assert!(core_b.set_master_gain(1.0));
                assert!(apply_loudness_preset(
                    &core_b,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert!(
                    (core_b.master_gain() - 1.122_018_4).abs() < 1e-4,
                    "got {}",
                    core_b.master_gain()
                );
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_refuses_corrected_below_floor_with_accurate_feedback() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                // Stamp the epoch at the (default) pre-change gain
                // 1.0, then drag the master gain far down: a real
                // -50 LUFS epoch reading corrects to ~= -76 LUFS at
                // gain 0.05 (ratio ~= -26 dB) — below the meter
                // floor. That must refuse as below-floor, not as
                // "no measured loudness".
                assert!(core.set_master_gain(1.0));
                assert!(core.set_master_gain(0.05));
                let depth_before = core.undo_depth();
                assert!(!apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-50.0),
                    MeasuredTruePeak::Silence,
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), 0.05);
                assert_eq!(core.undo_depth(), depth_before);
                assert_eq!(selected_loudness_preset(), None);
                let feedback = app.transport_feedback.get().expect("refusal feedback");
                assert!(
                    feedback.contains("below the meter floor"),
                    "feedback must name the corrected floor: {feedback}"
                );
                assert!(
                    !feedback.contains("no measured loudness"),
                    "feedback must not claim nothing was measured: {feedback}"
                );

                // A non-finite integrated reading likewise refuses
                // with its own accurate text, gain untouched.
                assert!(!apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(f32::NAN),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), 0.05);
                assert!(
                    app.transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("non-finite loudness")),
                    "{:?}",
                    app.transport_feedback.get()
                );
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }
