

    #[test]
    fn embedded_control_room_state_is_validated_with_project_document() {
        let mut document = ProjectDocument::from_layout_json("Demo", 120.0, 48_000.0, "[]")
            .expect("empty layout should be valid");
        let mut state = crate::control_room::ControlRoomState::default();
        state.monitor_outputs.clear();
        document.control_room = Some(state);
        assert!(document.validate().is_err());
    }

    #[test]
    fn truncated_project_layout_prefixes_never_hydrate_successfully() {
        let valid = r#"[{"id":1,"name":"Track","track_type":"Audio","volume":1.0,"pan":0.0,"regions":[{"id":2,"path":"a.wav","start":0,"len":64}]}]"#;
        for end in 0..valid.len() {
            let prefix = &valid[..end];
            assert!(
                ProjectDocument::from_layout_json("Truncated", 120.0, 48_000.0, prefix).is_err(),
                "truncated prefix at {end} must be rejected"
            );
        }
    }

    #[test]
    fn mutated_project_layout_corpus_never_panics_or_accepts_invalid_state() {
        let valid = br#"[{"id":1,"name":"Track","track_type":"Audio","volume":1.0,"pan":0.0,"regions":[{"id":2,"path":"a.wav","start":0,"len":64}]}]"#;
        for index in 0..valid.len() {
            let mut mutated = valid.to_vec();
            mutated[index] ^= 0xff;
            let result = std::panic::catch_unwind(|| {
                ProjectDocument::from_layout_json(
                    "Mutated",
                    120.0,
                    48_000.0,
                    std::str::from_utf8(&mutated).unwrap_or("<invalid utf8>"),
                )
            });
            assert!(result.is_ok(), "mutation at {index} must not panic");
            if let Ok(Ok(document)) = result {
                assert!(
                    document.validate().is_ok(),
                    "accepted mutation at {index} must validate"
                );
            }
        }

        let unknown_fields = r#"[{"id":1,"name":"Track","track_type":"Audio","volume":1.0,"pan":0.0,"future_field":{"nested":true},"regions":[]}]"#;
        assert!(
            ProjectDocument::from_layout_json("Unknown", 120.0, 48_000.0, unknown_fields).is_ok()
        );
    }

    #[test]
    fn region_ids_are_unique_across_tracks() {
        let layout = r#"[
            {"id":1,"name":"A","regions":[{"id":7,"path":"a.wav","start":0,"len":64}]},
            {"id":2,"name":"B","regions":[{"id":7,"path":"b.wav","start":0,"len":64}]}
        ]"#;
        assert!(ProjectDocument::from_layout_json("Demo", 120.0, 48_000.0, layout).is_err());
    }

    #[test]
    fn unsupported_schema_is_rejected_on_load() {
        let path = temp_path("json");
        std::fs::write(&path, br#"{"schema_version":99}"#).unwrap();
        let result = ProjectDocument::load(path.to_str().unwrap());
        assert!(result.is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn invalid_native_fields_are_rejected_before_hydration() {
        let mut document = ProjectDocument {
            schema_version: PROJECT_SCHEMA_VERSION,
            contract_version: PROJECT_CONTRACT_VERSION,
            project_id: new_project_id(),
            metadata: ProjectMetadata {
                name: "Demo".into(),
                version: PROJECT_SCHEMA_VERSION,
                bpm: 128.0,
                tracks_count: 1,
                key_root: 0,
                scale_type: 0,
            },
            sample_rate: 48_000.0,
            master_gain: 1.0,
            cycle_start_sample: 0,
            cycle_end_sample: 0,
            cycle_enabled: false,
            punch_start_sample: None,
            punch_end_sample: None,
            punch_enabled: false,
            metronome_enabled: false,
            aux_track_ids: Vec::new(),
            comp_takes: Vec::new(),
            comp_segments: Vec::new(),
            tracks: vec![ProjectTrack {
                id: 1,
                name: "Track".into(),
                track_type: "Unknown".into(),
                volume: 1.0,
                pan: 0.0,
                spatial_x: 0.0,
                spatial_y: 0.0,
                spatial_z: 0.0,
                midi_transpose: None,
                midi_velocity_shift: None,
                midi_velocity_scale: None,
                midi_velocity_compression: None,
                midi_velocity_limit: None,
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
                plugin_types: Vec::new(),
                plugin_bypasses: Vec::new(),
                plugin_parameter_values: Vec::new(),
                plugin_states: Vec::new(),
                plugin_gui_states: Vec::new(),
                plugin_state_versions: Vec::new(),
                sandbox_plugin_paths: Vec::new(),
                sandbox_plugin_states: Vec::new(),
                sandbox_plugin_state_versions: Vec::new(),
                expression_map: Vec::new(),
                expression_map_pro: None,
            }],
            regions: Vec::new(),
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
            track_versions: Vec::new(),
            audio_track_versions: Vec::new(),
            score_system_breaks: Vec::new(),
            score_page_breaks: Vec::new(),
            score_publication: Default::default(),
            workspace_layouts: Default::default(),
        };
        assert!(document.validate().is_err());

        document.tracks[0].track_type = "Audio".into();
        document.tracks[0].pan = 2.0;
        assert!(document.validate().is_err());

        document.tracks[0].pan = 0.0;
        document.sample_rate = 48_000.5;
        assert!(document.validate().is_err());
    }

    #[test]
    fn native_track_type_mapping_is_explicit() {
        assert_eq!(ProjectDocument::native_track_type_code("Audio").unwrap(), 0);
        assert_eq!(ProjectDocument::native_track_type_code("Midi").unwrap(), 1);
        assert_eq!(
            ProjectDocument::native_track_type_code("Instrument").unwrap(),
            2
        );
        assert_eq!(ProjectDocument::native_track_type_code("Bus").unwrap(), 3);
        assert_eq!(ProjectDocument::native_track_type_code("Aux").unwrap(), 3);
        assert_eq!(ProjectDocument::native_track_type_code("Vocal").unwrap(), 4);
        assert_eq!(ProjectDocument::native_track_type_code("Video").unwrap(), 5);
        assert!(ProjectDocument::native_track_type_code("audio").is_err());
    }

    #[test]
    fn project_identity_is_stable_across_serialization() {
        let document =
            ProjectDocument::from_layout_json("Identity", 120.0, 48_000.0, "[]").unwrap();
        assert!(Uuid::parse_str(&document.project_id).is_ok());
        let bytes = serde_json::to_vec(&document).unwrap();
        let restored: ProjectDocument = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.project_id, document.project_id);
        let other = ProjectDocument::from_layout_json("Identity", 120.0, 48_000.0, "[]").unwrap();
        assert_ne!(other.project_id, document.project_id);
    }

    #[test]
    fn freeze_artifact_metadata_round_trips_with_project() {
        let mut document = ProjectDocument::from_layout_json(
            "Freeze", 120.0, 48_000.0,
            r#"[{"id":1,"name":"Synth","track_type":"Instrument","volume":1.0,"pan":0.0,"regions":[]}]"#,
        ).unwrap();
        document.freeze_artifacts.push(FreezeArtifactContract {
            track_id: 1,
            project_generation: 4,
            audio_generation: 8,
            total_samples: 48_000,
            sample_rate: 48_000,
            path: "freeze/track-1.wav".into(),
            content_checksum: 123,
        });
        document.validate().unwrap();
        let restored: ProjectDocument =
            serde_json::from_slice(&serde_json::to_vec(&document).unwrap()).unwrap();
        assert_eq!(restored.freeze_artifacts, document.freeze_artifacts);
    }

    #[test]
    fn freeze_artifact_must_reference_an_existing_track() {
        let mut document =
            ProjectDocument::from_layout_json("Freeze", 120.0, 48_000.0, "[]").unwrap();
        document.freeze_artifacts.push(FreezeArtifactContract {
            track_id: 9,
            project_generation: 1,
            audio_generation: 1,
            total_samples: 1,
            sample_rate: 48_000,
            path: "freeze.wav".into(),
            content_checksum: 1,
        });
        assert!(document.validate().is_err());
    }

    #[test]
    fn aggregate_project_limits_reject_resource_exhaustion_inputs() {
        let mut document =
            ProjectDocument::from_layout_json("Limits", 120.0, 48_000.0, "[]").unwrap();
        document.tracks = (1..=(MAX_PROJECT_TRACKS as u32 + 1))
            .map(|id| ProjectTrack {
                id,
                name: format!("Track {id}"),
                track_type: "Audio".into(),
                volume: 1.0,
                pan: 0.0,
                spatial_x: 0.0,
                spatial_y: 0.0,
                spatial_z: 0.0,
                midi_transpose: None,
                midi_velocity_shift: None,
                midi_velocity_scale: None,
                midi_velocity_compression: None,
                midi_velocity_limit: None,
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
                plugin_types: Vec::new(),
                plugin_bypasses: Vec::new(),
                plugin_parameter_values: Vec::new(),
                plugin_states: Vec::new(),
                plugin_gui_states: Vec::new(),
                plugin_state_versions: Vec::new(),
                sandbox_plugin_paths: Vec::new(),
                sandbox_plugin_states: Vec::new(),
                sandbox_plugin_state_versions: Vec::new(),
                expression_map: Vec::new(),
                expression_map_pro: None,
            })
            .collect();
        document.metadata.tracks_count = document.tracks.len() as u32;
        assert!(document.validate().is_err());
    }

    #[test]
    fn scheduled_midi_notes_roundtrip_and_validate_against_tracks() {
        let mut document = ProjectDocument::from_layout_json(
            "MIDI",
            120.0,
            48_000.0,
            r#"[{"id":1,"name":"Keys","track_type":"Midi","volume":1.0,"pan":0.0,"regions":[]}]"#,
        )
        .unwrap();
        document.midi_notes.push(MidiNoteContract {
            region_id: 0,
            midi_channel: 0,
            articulation: 0,
            track_id: 1,
            pitch: 60,
            velocity: 100,
            start_sample: 48_000,
            length_samples: 24_000,
            lyric: "la".into(),
            phoneme: "la".into(),
            pitch_curve_cents: vec![0, 14, -8],
            vibrato_depth_cents: 28,
            portamento_samples: 1200,
            vibrato_rate_millihz: 5_000,
            probability: 100,
            repeat_count: 1,
            take_id: 0,
            voice: 0,
            grace: false,
            stem_up: None,
            fermata: false,
            volta: 0,
            slur_start: false,
            slur_end: false,
            hairpin: 0,
            breath: false,
            ottava: 0,
            ornament: 0,
            arpeggio: false,
            tremolo: 0,
            gliss_start: false,
            gliss_end: false,
            cue: false,
            harmonic: false,
            fingering: 0,
            let_ring: false,
            slash_head: false,
            string_number: 0,
            parenthesized: false,
            note_expression: Vec::new(),
        
            muted: false,});
        document.midi_events = vec![
            crate::midi::MIDIEvent {
                beat: 1.5,
                channel: 0,
                kind: crate::midi::MIDIEventKind::ControlChange {
                    controller: 74,
                    value: 96,
                },
            },
            crate::midi::MIDIEvent {
                beat: 2.0,
                channel: 0,
                kind: crate::midi::MIDIEventKind::SysEx {
                    data: vec![0x7d, 0x01, 0x02],
                },
            },
            crate::midi::MIDIEvent {
                beat: 2.5,
                channel: 1,
                kind: crate::midi::MIDIEventKind::Midi2ChannelVoice {
                    status: 0x9,
                    index: 60,
                    value: 0x8000_0000,
                },
            },
        ];
        document.validate().unwrap();
        let restored: ProjectDocument =
            serde_json::from_slice(&serde_json::to_vec(&document).unwrap()).unwrap();
        assert_eq!(restored.midi_notes, document.midi_notes);
        assert_eq!(restored.midi_events, document.midi_events);
        document.midi_notes[0].portamento_samples = 24_001;
        assert!(document.validate().is_err());
        document.midi_notes[0].portamento_samples = 1_200;
        document.midi_notes[0].track_id = 99;
        assert!(document.validate().is_err());
    }

    #[test]
    fn reproducibility_manifest_is_deterministic_and_tracks_content_changes() {
        let mut document = ProjectDocument::from_layout_json(
            "Manifest",
            120.0,
            48_000.0,
            r#"[{"id":1,"name":"Vocal","track_type":"Audio","volume":1.0,"pan":0.0,"regions":[]}]"#,
        )
        .unwrap();
        let first = document.reproducibility_manifest().unwrap();
        let round_tripped: ProjectDocument =
            serde_json::from_slice(&serde_json::to_vec(&document).unwrap()).unwrap();
        let second = round_tripped.reproducibility_manifest().unwrap();
        assert_eq!(first["snapshot_sha256"], second["snapshot_sha256"]);
        assert_eq!(
            first["asset_reference_sha256"],
            second["asset_reference_sha256"]
        );
        document.master_gain = 0.75;
        let changed = document.reproducibility_manifest().unwrap();
        assert_ne!(first["snapshot_sha256"], changed["snapshot_sha256"]);
        assert_eq!(
            first["asset_reference_sha256"],
            changed["asset_reference_sha256"]
        );
    }
    #[test]
    fn step_sequencer_lane_steps_default_and_skip() {
        // Batch 472: full windows are the default and stay out of
        // the serialized form; a shortened lane serializes and
        // round-trips; legacy JSON without the field loads full.
        let pattern = StepSequencerPatternContract {
            track_id: 1,
            region_id: 0,
            lane_pitches: [36, 38, 42, 46, 40, 45],
            resolution: 16,
            feel: 0,
            lane_steps: [128; 6],
        };
        let json = serde_json::to_string(&pattern).unwrap();
        assert!(!json.contains("lane_steps"), "full windows skip: {json}");
        let back: StepSequencerPatternContract = serde_json::from_str(&json).unwrap();
        assert_eq!(back.lane_steps, [128; 6]);

        let mut short = pattern;
        short.lane_steps = [16, 128, 8, 128, 128, 4];
        let json = serde_json::to_string(&short).unwrap();
        assert!(
            json.contains("\"lane_steps\":[16,128,8,128,128,4]"),
            "{json}"
        );
        let back: StepSequencerPatternContract = serde_json::from_str(&json).unwrap();
        assert_eq!(back.lane_steps, short.lane_steps);
    }

    #[test]
    fn key_signature_events_validate_and_resolve_at_beat() {
        // Batch 477: canonical strictly-increasing beats are
        // required; resolution falls back before the first event.
        let ev = |beat: f64, fifths: i8, minor: bool| {
            crate::project_contracts::KeySignatureEventContract {
                beat,
                fifths,
                minor,
            }
        };
        assert!(ev(0.0, 0, false).validate().is_ok());
        assert!(ev(-1.0, 0, false).validate().is_err());
        assert!(ev(0.0, 8, false).validate().is_err());
        assert!(ev(f64::NAN, 0, false).validate().is_err());

        let fallback = crate::project_contracts::KeySignatureContract::from_fifths(
            0,
            crate::project_contracts::KeySignatureMode::Major,
        )
        .unwrap();
        let events = vec![ev(4.0, 1, false), ev(8.0, -2, true)];
        assert_eq!(
            crate::project_contracts::key_signature_at(&events, 0.0, fallback),
            fallback
        );
        assert_eq!(
            crate::project_contracts::key_signature_at(&events, 3.99, fallback),
            fallback
        );
        assert_eq!(
            crate::project_contracts::key_signature_at(&events, 4.0, fallback),
            crate::project_contracts::KeySignatureContract::from_fifths(
                1,
                crate::project_contracts::KeySignatureMode::Major
            )
            .unwrap()
        );
        assert_eq!(
            crate::project_contracts::key_signature_at(&events, 100.0, fallback),
            crate::project_contracts::KeySignatureContract::from_fifths(
                -2,
                crate::project_contracts::KeySignatureMode::Minor
            )
            .unwrap()
        );
        assert_eq!(
            crate::project_contracts::key_signature_at(&events, f64::NAN, fallback),
            fallback
        );

        // Document validation: canonical order or refusal.
        let mut document =
            ProjectDocument::from_layout_json("Keys", 120.0, 48_000.0, "[]").unwrap();
        document.key_signature_events = vec![ev(8.0, -2, true), ev(4.0, 1, false)];
        assert!(
            document.validate().is_err(),
            "descending beats must refuse: {:?}",
            document.key_signature_events
        );
        document.key_signature_events = vec![ev(4.0, 1, false), ev(4.0, 2, false)];
        assert!(document.validate().is_err(), "duplicate beats must refuse");
        document.key_signature_events = vec![ev(4.0, 1, false), ev(8.0, -2, true)];
        document.validate().unwrap();
        // Empty timeline serializes identically to legacy (field
        // skipped), non-empty round-trips.
        document.key_signature_events.clear();
        let json = serde_json::to_string(&document).unwrap();
        assert!(!json.contains("key_signature_events"), "{json}");
    }
