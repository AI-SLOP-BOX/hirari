    #[test]
    fn automation_diagnostics_reject_malformed_points_and_nonfinite_values() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        let odd: serde_json::Value =
            serde_json::from_str(&core.set_automation_data_diagnostic_json(1, 2, vec![0.0, 0.5]))
                .expect("automation diagnostic must be JSON");
        assert_eq!(odd["code"], "invalid_automation_points");

        let nan: serde_json::Value = serde_json::from_str(
            &core.set_automation_data_diagnostic_json(1, 2, vec![0.0, f64::NAN, 0.0]),
        )
        .expect("automation diagnostic must be JSON");
        assert_eq!(nan["code"], "non_finite_automation_points");

        let parameter: serde_json::Value =
            serde_json::from_str(&core.set_plugin_parameter_diagnostic_json(1, 0, 2, f32::NAN))
                .expect("parameter diagnostic must be JSON");
        assert_eq!(parameter["code"], "non_finite_parameter");
    }

    #[test]
    fn tempo_diagnostics_reject_invalid_control_values() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        let bpm: serde_json::Value =
            serde_json::from_str(&core.set_tempo_diagnostic_json(f32::NAN))
                .expect("tempo diagnostic must be JSON");
        assert_eq!(bpm["code"], "non_finite_tempo");

        let event: serde_json::Value =
            serde_json::from_str(&core.set_tempo_event_diagnostic_json(-1.0, 120.0, false))
                .expect("tempo event diagnostic must be JSON");
        assert_eq!(event["code"], "tempo_event_out_of_range");

        let missing: serde_json::Value =
            serde_json::from_str(&core.remove_tempo_event_diagnostic_json(999.0))
                .expect("tempo removal diagnostic must be JSON");
        assert_eq!(missing["code"], "tempo_event_not_found");

        let macro_value: serde_json::Value =
            serde_json::from_str(&core.set_macro_value_diagnostic_json(128, 0.5))
                .expect("macro diagnostic must be JSON");
        assert_eq!(macro_value["code"], "invalid_macro_value");

        let synth: serde_json::Value =
            serde_json::from_str(&core.set_preview_synth_engine_diagnostic_json(3))
                .expect("preview synth diagnostic must be JSON");
        assert_eq!(synth["code"], "unsupported_preview_synth");

        let pad: serde_json::Value =
            serde_json::from_str(&core.assign_preview_drum_pad_diagnostic_json(16, None))
                .expect("preview pad diagnostic must be JSON");
        assert_eq!(pad["code"], "invalid_preview_pad");

        let scan: serde_json::Value = serde_json::from_str(
            &core.scan_preview_audio_diagnostic_json("/definitely/missing-preview-directory"),
        )
        .expect("preview scan diagnostic must be JSON");
        assert_eq!(scan["code"], "preview_directory_not_found");

        let preload: serde_json::Value =
            serde_json::from_str(&core.preload_preview_audio_diagnostic_json(99_999))
                .expect("preview preload diagnostic must be JSON");
        assert_eq!(preload["code"], "preview_asset_not_found");

        let trigger: serde_json::Value =
            serde_json::from_str(&core.trigger_preview_drum_pad_diagnostic_json(0))
                .expect("preview trigger diagnostic must be JSON");
        assert_eq!(trigger["code"], "preview_pad_unavailable");
    }

    #[test]
    fn region_and_video_diagnostics_reject_invalid_control_values() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        let bad_target: serde_json::Value =
            serde_json::from_str(&core.move_region_diagnostic_json(0, 0, 1.0))
                .expect("region diagnostic must be JSON");
        assert_eq!(bad_target["code"], "invalid_region_target");

        let bad_value: serde_json::Value =
            serde_json::from_str(&core.set_region_gain_diagnostic_json(1, 1, f32::NAN))
                .expect("region diagnostic must be JSON");
        assert_eq!(bad_value["code"], "invalid_region_value");

        let stale: serde_json::Value =
            serde_json::from_str(&core.set_region_trim_diagnostic_json(999_999, 999_999, 0.0, 1.0))
                .expect("region diagnostic must be JSON");
        assert_eq!(stale["code"], "region_not_found_or_rejected");
        assert_eq!(stale["affected_object"], "track:999999/region:999999");

        let bad_position: serde_json::Value =
            serde_json::from_str(&core.request_video_frame_diagnostic_json(f64::NAN))
                .expect("video diagnostic must be JSON");
        assert_eq!(bad_position["code"], "invalid_video_position");

        let missing: serde_json::Value = serde_json::from_str(
            &core.load_video_diagnostic_json("/definitely/missing/hirari-video.mov"),
        )
        .expect("video diagnostic must be JSON");
        assert_eq!(missing["code"], "video_not_found");

        let render: serde_json::Value =
            serde_json::from_str(&core.start_render_diagnostic_json("/tmp/hirari-output.mp3"))
                .expect("render diagnostic must be JSON");
        assert_eq!(render["code"], "invalid_render_path");

        let spatial: serde_json::Value =
            serde_json::from_str(&core.set_spatial_position_diagnostic_json(1, f32::NAN, 0.0, 0.0))
                .expect("spatial diagnostic must be JSON");
        assert_eq!(spatial["code"], "invalid_track_command");

        let phase: serde_json::Value =
            serde_json::from_str(&core.set_phase_invert_diagnostic_json(999_999, true))
                .expect("phase diagnostic must be JSON");
        assert_eq!(phase["code"], "track_not_found_or_rejected");

        let eq: serde_json::Value = serde_json::from_str(&core.set_track_eq_diagnostic_json(
            1,
            f32::INFINITY,
            0.0,
            0.0,
            1.0,
        ))
        .expect("EQ diagnostic must be JSON");
        assert_eq!(eq["code"], "invalid_track_command");

        let missing_eq: serde_json::Value =
            serde_json::from_str(&core.set_track_eq_diagnostic_json(999_999, 0.0, 0.0, 0.0, 1.0))
                .expect("missing EQ target diagnostic must be JSON");
        assert_eq!(missing_eq["code"], "track_not_found_or_rejected");

        let reverse: serde_json::Value =
            serde_json::from_str(&core.set_region_reverse_diagnostic_json(0, 1, true))
                .expect("reverse diagnostic must be JSON");
        assert_eq!(reverse["code"], "invalid_region_target");

        let vocal: serde_json::Value =
            serde_json::from_str(&core.execute_vocal_remover_diagnostic_json(999_999))
                .expect("vocal remover diagnostic must be JSON");
        assert_eq!(vocal["code"], "track_not_found_or_rejected");

        let articulation: serde_json::Value =
            serde_json::from_str(&core.set_articulation_map_diagnostic_json(999_999, "legato"))
                .expect("articulation diagnostic must be JSON");
        assert_eq!(articulation["code"], "track_not_found_or_rejected");
    }

    #[test]
    fn native_plugin_state_diagnostic_rejects_oversize_payload() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        let diagnostic = core.set_plugin_state_diagnostic(1, 0, &vec![0u8; 4 * 1024 * 1024 + 1]);
        assert!(!diagnostic.ok);
        assert_eq!(diagnostic.code, "state_oversize");
    }

    #[test]
    fn plugin_state_read_diagnostic_distinguishes_missing_state() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        let track_id = core.add_track(0);
        assert!(core.add_plugin(track_id, 0));
        let value: serde_json::Value = serde_json::from_str(
            &core.plugin_state_diagnostic_json(track_id, 99),
        )
        .expect("plugin state diagnostic must be JSON");
        assert_eq!(value["ok"], false);
        assert_eq!(value["code"], "plugin_state_unavailable");
        let _ = core.remove_track(track_id);
    }

    #[test]
    fn sandbox_state_diagnostic_rejects_oversize_payload_without_touching_native() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        let diagnostic =
            core.sandbox_plugin_state_diagnostic(1, 0, &vec![0u8; 4 * 1024 * 1024 + 1]);
        assert!(!diagnostic.ok);
        assert_eq!(diagnostic.code, 1);
        assert_eq!(diagnostic.message, "state-oversize");
    }

    #[test]
    fn plugin_state_mutation_corpus_never_panics_or_reports_success_without_storage() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        let track_id = core.add_track(0);
        assert!(core.add_plugin(track_id, 0));

        let mut state = 0x1234_5678_u32;
        for length in 1..=256usize {
            let mut payload = vec![0u8; length];
            for byte in &mut payload {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                *byte = state as u8;
            }
            let diagnostic = core.set_plugin_state_diagnostic(track_id, 0, &payload);
            if diagnostic.ok {
                // Native processors may normalize a state payload to their
                // fixed public representation; success must still leave a
                // readable, bounded state rather than claiming arbitrary
                // bytes were preserved verbatim.
                let stored = core.plugin_state(track_id, 0);
                assert!(!stored.is_empty() && stored.len() <= 4 * 1024 * 1024);
            }
        }
        let _ = core.remove_track(track_id);
    }

    #[test]
    fn mixing_advice_diagnostic_rejects_empty_title() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let value: serde_json::Value =
            serde_json::from_str(&core.execute_mixing_advice_diagnostic_json("  ".to_owned()))
                .expect("diagnostic JSON");
        assert_eq!(value["code"], "invalid_mixing_advice_title");
    }

    #[test]
    fn render_validation_diagnostic_preserves_read_errors() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let value: serde_json::Value =
            serde_json::from_str(&core.validate_render_output_diagnostic_json(
                "/tmp/hirari-missing-validation-output.wav",
                false,
            ))
            .expect("diagnostic JSON");
        assert_eq!(value["code"], "render_output_unreadable");
        assert_eq!(value["retryable"], true);
    }

    #[test]
    fn native_wav_diagnostic_preserves_missing_file_reason() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let value: serde_json::Value = serde_json::from_str(
            &core.read_wav_diagnostic_json("/tmp/hirari-missing-native-wave64.w64", 1),
        )
        .expect("diagnostic JSON");
        assert_eq!(value["ok"], false);
        assert_eq!(value["format"], "WAVE64");
        // The point of this test is that the native reason survives the FFI
        // boundary instead of collapsing to a generic failure. Match the
        // platform spellings of "the file does not exist" and additionally
        // require the echoed path, which proves the decoder's own error text
        // was carried through rather than synthesised by the caller.
        let error = value["error"].as_str().expect("error must be a string");
        let missing = error.contains("not found")
            || error.contains("No such file")
            || error.contains("cannot find the file");
        assert!(
            missing,
            "expected a missing-file reason, got: {error}"
        );
        assert!(
            error.contains("hirari-missing-native-wave64.w64"),
            "diagnostic must echo the failing path, got: {error}"
        );
    }

    #[test]
    fn undo_and_redo_diagnostics_report_empty_history() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let undo: serde_json::Value =
            serde_json::from_str(&core.undo_diagnostic_json()).expect("undo diagnostic JSON");
        let redo: serde_json::Value =
            serde_json::from_str(&core.redo_diagnostic_json()).expect("redo diagnostic JSON");
        assert_eq!(undo["code"], "undo_history_empty");
        assert_eq!(redo["code"], "redo_history_empty");
    }

    #[test]
    fn comping_undo_redo_failure_keeps_entry_on_source_stack() {
        // A snapshot that fails the comping audit (take id 0) makes
        // restore_comping_snapshot_json return false. Undo/redo must
        // then report the failure and leave the entry on its source
        // stack instead of moving it across as if it had succeeded.
        let invalid = crate::comping::CompingOrchestrator {
            takes: vec![crate::comping::Take {
                id: 0,
                name: "bad".to_owned(),
                start_sample: 0,
                end_sample: 10,
                regions: Vec::new(),
                lane: false,
            }],
            current_comp: Vec::new(),
        };
        let valid = crate::comping::CompingOrchestrator::default();

        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(
            !core.restore_comping_snapshot_json(
                &serde_json::to_string(&invalid).expect("serialize invalid snapshot")
            ),
            "fixture snapshot must actually fail restore"
        );
        core.comping_history
            .lock()
            .expect("comping history lock")
            .push(crate::CompingHistoryEntry {
                before: invalid.clone(),
                after: valid.clone(),
                native_undo_depth: None,
            });
        let undo: serde_json::Value =
            serde_json::from_str(&core.undo_diagnostic_json()).expect("undo diagnostic JSON");
        assert_eq!(undo["ok"], false, "failed restore must not report success: {undo}");
        assert_eq!(undo["code"], "comping_undo_restore_failed");
        assert_eq!(
            core.comping_history.lock().expect("history lock").len(),
            1,
            "entry must stay on the undo stack"
        );
        assert_eq!(
            core.comping_redo_history.lock().expect("redo lock").len(),
            0,
            "entry must not move to the redo stack"
        );

        let core = crate::HirariCore::new().expect("core must initialize");
        core.comping_redo_history
            .lock()
            .expect("comping redo lock")
            .push(crate::CompingHistoryEntry {
                before: valid,
                after: invalid,
                native_undo_depth: None,
            });
        let redo: serde_json::Value =
            serde_json::from_str(&core.redo_diagnostic_json()).expect("redo diagnostic JSON");
        assert_eq!(redo["ok"], false, "failed restore must not report success: {redo}");
        assert_eq!(redo["code"], "comping_redo_restore_failed");
        assert_eq!(
            core.comping_redo_history.lock().expect("redo lock").len(),
            1,
            "entry must stay on the redo stack"
        );
        assert_eq!(
            core.comping_history.lock().expect("history lock").len(),
            0,
            "entry must not move to the undo stack"
        );
    }

    #[test]
    fn low_latency_mode_is_exposed_through_the_core_boundary() {
        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(!core.low_latency_mode());
        assert!(core.set_low_latency_mode(true));
        assert!(core.low_latency_mode());
        assert!(core.set_low_latency_mode(false));
        assert!(!core.low_latency_mode());
    }

    #[test]
    fn tonal_and_codepad_apis_work_through_core_boundary() {
        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(core.set_tonal_scale(0, 0));
        assert!(core.is_note_in_tonal_scale(60));
        assert!(!core.is_note_in_tonal_scale(61));
        assert_eq!(core.generate_chord_notes(0, 4, 0), vec![48, 52, 55]);
        assert!(core.generate_chord_notes(0, 4, 99).is_empty());
    }

    #[test]
    fn transport_diagnostics_report_applied_state() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let playhead: serde_json::Value =
            serde_json::from_str(&core.set_playhead_diagnostic_json(1234))
                .expect("playhead diagnostic JSON");
        assert_eq!(playhead["ok"], true);
        assert_eq!(playhead["playhead"], 1234);
        let playing: serde_json::Value =
            serde_json::from_str(&core.set_playing_diagnostic_json(false))
                .expect("playing diagnostic JSON");
        assert_eq!(playing["ok"], true);
        assert_eq!(playing["playing"], false);
    }

    #[test]
    fn transport_and_midi_void_compatibility_diagnostics_are_structured() {
        let core = crate::HirariCore::new().expect("core must initialize");
        for value in [
            core.set_loop_diagnostic_json(true),
            core.set_test_tone_diagnostic_json(false),
            core.clear_midi_notes_diagnostic_json(),
        ] {
            let json: serde_json::Value = serde_json::from_str(&value).expect("diagnostic JSON");
            assert_eq!(json["ok"], true);
        }
        let invalid: serde_json::Value =
            serde_json::from_str(&core.set_midi_note_diagnostic_json(0, 128, 128, 0, 0))
                .expect("MIDI note diagnostic JSON");
        assert_eq!(invalid["code"], "invalid_midi_note");
        let preset: serde_json::Value =
            serde_json::from_str(&core.load_plugin_preset_diagnostic_json(0, 0, ""))
                .expect("preset diagnostic JSON");
        assert_eq!(preset["code"], "invalid_plugin_preset_target");
    }

    #[test]
    fn project_v2_hydration_diagnostic_is_structured_for_invalid_input() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let value: serde_json::Value =
            serde_json::from_str(&core.load_project_v2_diagnostic_json(""))
                .expect("project hydration diagnostic JSON");
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"]["code"], "project_hydration_failed");
        assert!(value["error"]["generation"].as_u64().is_some());
    }

    #[test]
    fn ara2_sdk_info_reports_vendored_state_shape() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let info: serde_json::Value =
            serde_json::from_str(&core.ara2_sdk_info_json()).expect("ARA SDK info JSON");
        assert_eq!(info["ok"], true);
        assert_eq!(
            info["verified"], true,
            "verified: one ARA plug-in with an editor completed bind + in-app pixels (see ara2_sdk_info_json docs)"
        );
        let vendored = info["vendored"].as_bool().expect("vendored flag");
        if vendored {
            assert_eq!(
                info["license"], "Apache-2.0",
                "vendored build must report the SDK license: {info}"
            );
            assert_eq!(info["host_mode"], "native-headers-linked");
            assert_eq!(info["probe_ok"], true, "vendored probe TU must pass: {info}");
            assert_eq!(info["api_version"], "2.3.0", "vendored SDK version: {info}");
            assert_eq!(
                info["host_layout_ok"], true,
                "Rust host mirrors must match the vendored headers: {info}"
            );
            assert_eq!(info["desired_api_generation"], 4, "ARA 2.0 Final: {info}");
            assert!(
                matches!(info["config_min_size"].as_u64(), Some(20 | 24)),
                "ARAInterfaceConfiguration min size (packed x86 / natural ARM): {info}"
            );
        } else {
            assert_eq!(info["host_mode"], "sdk-neutral");
            assert!(
                info["license"].is_null(),
                "SDK-neutral build linked no SDK code and must not claim its license: {info}"
            );
        }
    }

    fn ara_auto_bind_track(
        id: u32,
        plugin_types: Vec<u32>,
        sandbox_plugin_paths: Vec<String>,
    ) -> crate::project::ProjectTrack {
        crate::project::ProjectTrack {
            id,
            name: format!("Track {id}"),
            track_type: "Audio".into(),
            volume: 1.0,
            pan: 0.0,
            spatial_x: 0.0,
            spatial_y: 0.0,
            spatial_z: 0.0,
            muted: false,
            solo: false,
            record_armed: false,
            phase_invert: false,
            follow_chord_track: false,
            color: None,
            hidden: false,
            input_monitor_mode: 0,
            deactivated: false,
            track_delay_samples: 0,
            volume_automation: Vec::new(),
            pan_automation: Vec::new(),
            track_delay_automation: Vec::new(),
            plugin_automation: Vec::new(),
            plugin_types,
            plugin_bypasses: Vec::new(),
            plugin_parameter_values: Vec::new(),
            plugin_states: Vec::new(),
            plugin_gui_states: Vec::new(),
            plugin_state_versions: Vec::new(),
            sandbox_plugin_paths,
            sandbox_plugin_states: Vec::new(),
            sandbox_plugin_state_versions: Vec::new(),
            expression_map: Vec::new(),
            expression_map_pro: None,
        }
    }

    fn ara_auto_bind_region(id: u32, track_id: u32) -> crate::project::ProjectRegion {
        crate::project::ProjectRegion {
            id,
            track_id,
            name: "clip".into(),
            path: "tone.wav".into(),
            start: 0,
            length: 4_800,
            source_length: 4_800,
            source_sample_rate: 48_000,
            source_offset: 0,
            base_source_offset: 0,
            base_length: 4_800,
            base_start: Some(0),
            muted: false,
            locked: false,
            clip_gain: 1.0,
            fade_in_samples: 0,
            fade_out_samples: 0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: false,
            pitch_semitones: 0.0,
            reverse: false,
            loop_count: 1,
            sync_group: 0,
            processing_history: Vec::new(),
            range_edits: Vec::new(),
            audio_note_segments: Vec::new(),
        }
    }

    fn ara_auto_bind_document(
        tracks: Vec<crate::project::ProjectTrack>,
        regions: Vec<crate::project::ProjectRegion>,
    ) -> crate::project::ProjectDocument {
        crate::project::ProjectDocument {
            schema_version: 2,
            contract_version: 1,
            project_id: "ara-auto-bind".into(),
            metadata: crate::persistence::ProjectMetadata::default(),
            sample_rate: 48_000.0,
            master_gain: 1.0,
            cycle_start_sample: 0,
            cycle_end_sample: 0,
            cycle_enabled: false,
            punch_start_sample: None,
            punch_end_sample: None,
            punch_enabled: false,
            metronome_enabled: false,
            tracks,
            aux_track_ids: Vec::new(),
            regions,
            plugin_instances: Vec::new(),
            midi_learn_mappings: Vec::new(),
            midi_notes: Vec::new(),
            chord_track: Vec::new(),
            midi_events: Vec::new(),
            tempo_events: Vec::new(),
            time_signature_events: Vec::new(),
            macro_mappings: Vec::new(),
            macro_values: Vec::new(),
            warp_markers: Vec::new(),
            render_targets: Vec::new(),
            freeze_artifacts: Vec::new(),
            sidechain_routes: Vec::new(),
            feedback_routes: Vec::new(),
            audio_routes: Vec::new(),
            audio_input_assignments: Vec::new(),
            step_sequencer_patterns: Vec::new(),
            openutau_vocals: Vec::new(),
            comp_takes: Vec::new(),
            comp_segments: Vec::new(),
            track_stacks: Vec::new(),
            track_stack_base_volumes: Vec::new(),
            markers: Vec::new(),
            repeat_sections: Vec::new(),
            drum_lane_names: Vec::new(),
            arranger_sections: Vec::new(),
            groove_templates: Vec::new(),
            hitpoints: Vec::new(),
            clip_controller_events: Vec::new(),
            vca_groups: Vec::new(),
            hardware_inserts: Vec::new(),
            control_room: None,
            mix_snapshots: Vec::new(),
            ara2_document: None,
            key_signature_events: Vec::new(),
        }
    }

    // Automatic bind selection: only ARA-capable sandbox slots on
    // tracks with audio regions are selected (exactly once per slot,
    // regions in document order); capable-but-regionless tracks and
    // plain sandboxed plug-ins are excluded, and built-in inserts are
    // never candidates. Capability is injected here — the real probe
    // is worker-side and covered by the parse test below.
    #[test]
    fn ara2_auto_bind_candidates_select_capable_slots_on_region_tracks_only() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let document = ara_auto_bind_document(
            vec![
                ara_auto_bind_track(
                    11,
                    vec![u32::MAX, 7, u32::MAX],
                    vec!["ara.vst3".into(), "plain.vst3".into()],
                ),
                ara_auto_bind_track(22, vec![u32::MAX], vec!["ara.vst3".into()]),
                ara_auto_bind_track(33, vec![u32::MAX], vec!["plain.vst3".into()]),
            ],
            vec![
                ara_auto_bind_region(501, 11),
                ara_auto_bind_region(502, 11),
                ara_auto_bind_region(503, 33),
            ],
        );
        let native_track_ids: std::collections::HashMap<u32, u32> =
            [(11, 101), (22, 102), (33, 103)].into_iter().collect();
        let native_region_ids: std::collections::HashMap<u32, u32> =
            [(501, 901), (502, 902), (503, 903)].into_iter().collect();
        let candidates = core.ara2_auto_bind_candidates(
            &document,
            &native_track_ids,
            &native_region_ids,
            &mut |path: &str| path == "ara.vst3",
        );
        assert_eq!(candidates.len(), 1, "{candidates:?}");
        assert_eq!(candidates[0].track_id, 101);
        assert_eq!(candidates[0].plugin_index, 0);
        assert_eq!(candidates[0].region_ids, vec![901, 902]);
        assert_eq!(candidates[0].path, "ara.vst3");
    }

    // The capability probe parse: a factory id in the worker probe
    // document is the ARA-capable signal; absence, an empty id, and
    // malformed output all read as not capable. Built-in protocol
    // paths short-circuit to not capable without probing.
    #[test]
    fn ara2_probe_json_reports_ara_factory_from_worker_probe_shape() {
        assert!(crate::ara2_probe_json_reports_ara_factory(
            r#"{"parameters":[],"ara_factory_id":"org.example.factory","ara_api_lowest":3,"ara_api_highest":6,"ara_session":"bound"}"#
        ));
        assert!(!crate::ara2_probe_json_reports_ara_factory(
            r#"{"parameters":[]}"#
        ));
        assert!(!crate::ara2_probe_json_reports_ara_factory(
            r#"{"ara_factory_id":""}"#
        ));
        assert!(!crate::ara2_probe_json_reports_ara_factory("not json"));
        assert!(!crate::ara2_plugin_path_is_ara_capable(
            "builtin://passthrough"
        ));
        assert!(!crate::ara2_plugin_path_is_ara_capable(""));
    }

    // Post-load integration at the layers reachable without a real ARA
    // binary: a loaded-equivalent project (audio region + sandboxed
    // plug-in) auto-binds nothing under the real probe because the
    // built-in passthrough plug-in reports no ARA factory, while the
    // existing bind path lands on the slot idempotently. The cache to
    // mailbox seeding at spawn is asserted in the sandbox lifecycle
    // tests; the worker-side factory bind itself needs a real
    // ARA-capable plug-in and stays builder-verified.
    #[test]
    fn ara2_auto_bind_after_load_skips_plain_slot_and_binds_when_capable() {
        let fixture = CoreProjectLoadFixture::new("ara2-auto-bind");
        let audio = fixture.core.add_audio_track();
        assert_ne!(audio, 0);
        let wav = fixture.directory.join("ara2-auto-bind-tone.wav");
        write_test_tone_wav(&wav, 48_000, 4_800);
        assert!(fixture
            .core
            .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
        let region_id = fixture.region_id(audio);
        let inserted: serde_json::Value = serde_json::from_str(
            &fixture
                .core
                .add_sandboxed_plugin_diagnostic_json(audio, "builtin://passthrough"),
        )
        .expect("sandbox insert diagnostic JSON");
        assert_eq!(inserted["ok"], true, "{inserted}");

        let document = fixture.document();
        let layout = fixture.layout();
        let mut native_track_ids: std::collections::HashMap<u32, u32> =
            std::collections::HashMap::new();
        let mut native_region_ids: std::collections::HashMap<u32, u32> =
            std::collections::HashMap::new();
        let layout_tracks = layout
            .as_array()
            .expect("native layout must be an array")
            .clone();
        assert_eq!(layout_tracks.len(), document.tracks.len());
        for (document_track, layout_track) in
            document.tracks.iter().zip(layout_tracks.iter())
        {
            let native_track_id = layout_track["id"]
                .as_u64()
                .expect("native track id in layout") as u32;
            native_track_ids.insert(document_track.id, native_track_id);
            if let Some(layout_regions) = layout_track["regions"].as_array() {
                let document_regions: Vec<_> = document
                    .regions
                    .iter()
                    .filter(|region| region.track_id == document_track.id)
                    .collect();
                assert_eq!(document_regions.len(), layout_regions.len());
                for (document_region, layout_region) in
                    document_regions.iter().zip(layout_regions.iter())
                {
                    native_region_ids.insert(
                        document_region.id,
                        layout_region["id"]
                            .as_u64()
                            .expect("native region id in layout") as u32,
                    );
                }
            }
        }

        let outcomes = fixture.core.ara2_auto_bind_loaded_project(
            &document,
            &native_track_ids,
            &native_region_ids,
        );
        assert!(
            outcomes.is_empty(),
            "plain (non-ARA) slot must be untouched: {outcomes:?}"
        );

        for _ in 0..2 {
            let bound: serde_json::Value =
                serde_json::from_str(&fixture.core.ara2_bind_session_json(audio, 0, region_id))
                    .unwrap();
            assert_eq!(bound["ok"], true, "bind must land on the slot: {bound}");
            assert_eq!(bound["binds_on"], "worker_restart");
        }
    }

    #[test]
    fn external_sync_ui_boundary_updates_real_transport_state() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let configured: serde_json::Value =
            serde_json::from_str(&core.configure_external_sync_json("mtc", "midi:1", true))
                .expect("sync configuration JSON");
        assert_eq!(configured["ok"], true);
        assert_eq!(configured["enabled"], true);

        let disabled_mmc: serde_json::Value = serde_json::from_str(
            &crate::HirariCore::new()
                .expect("second core")
                .external_sync_mmc_json(&[0xf0, 0x7f, 0x00, 0x06, 0x02, 0xf7]),
        )
        .expect("MMC diagnostic JSON");
        assert_eq!(disabled_mmc["ok"], false);

        let mtc: serde_json::Value =
            serde_json::from_str(&core.external_sync_mtc_json(1, 2, 3, 4, 25))
                .expect("MTC diagnostic JSON");
        assert_eq!(mtc["ok"], true);
        assert_eq!(mtc["timecode"]["fps"], 25);
        let status: serde_json::Value =
            serde_json::from_str(&core.external_sync_status_json()).expect("sync status JSON");
        assert_eq!(status["running"], true);
    }
