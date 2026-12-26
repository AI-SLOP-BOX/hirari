

    #[test]
    fn musicxml_import_reads_compressed_mxl_exports() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let parts = vec![crate::musicxml::MusicXmlExportPart {
            name: "Strings".to_owned(),
            notes: vec![crate::musicxml::MusicXmlExportNote {
                start_beat: 0.0,
                length_beats: 1.0,
                pitch: 67,
                velocity: 90,
                voice: 0,
                lyric: String::new(),
                grace: false,
                hairpin: 0,
                fermata: false,
                volta: 0,
                breath: false,
                slur_start: false,
                slur_end: false,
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
                stem_up: None,
            }],
        }];
        let bytes = crate::musicxml::export_musicxml_mxl(
            &parts,
            &[],
            &[],
            "Mxl Import",
            &[crate::project_contracts::KeySignatureEventContract {
                beat: 0.0,
                fifths: 1,
                minor: false,
            }],
            &crate::project_contracts::KeySignatureContract::default(),
            &[],
        )
            .expect("mxl fixture must export");
        let path = temp_path("score.mxl");
        std::fs::write(&path, &bytes).expect("fixture must write");

        let report = core
            .import_musicxml_file(path.to_str().unwrap())
            .expect(".mxl import must succeed");
        assert_eq!(report.tracks, 1);
        assert_eq!(report.notes, 1);
        // Batch 465: the fixture's G-major key becomes the
        // project key on import.
        assert_eq!(
            core.key_signature(),
            crate::project_contracts::KeySignatureContract::from_fifths(
                1,
                crate::project_contracts::KeySignatureMode::Major,
            )
            .expect("one sharp is valid")
        );
        let notes: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let notes = notes.as_array().expect("notes array");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["pitch"], 67);
        assert_eq!(report.controllers_written, 0, "MusicXML carries no controllers");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn midi_import_writes_controller_lanes_and_reports_counts() {
        use crate::project_contracts::ClipControllerKind;
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let path = temp_path("controllers.mid");
        std::fs::write(&path, smf_with_controllers()).expect("fixture must write");

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.import_midi_file_diagnostic_json(path.to_str().unwrap()),
        )
        .expect("diagnostic must parse");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["tracks"], 1);
        assert_eq!(diagnostic["notes"], 2);
        assert_eq!(
            diagnostic["controllers_written"], 5,
            "bend x2 + CC1 x2 + CC11 x1: {diagnostic}"
        );
        assert_eq!(diagnostic["dropped_out_of_range"], 0);
        assert_eq!(diagnostic["dropped_lane_cap"], 0);

        let track_id = imported_track_id(&core, "Lead");
        let beat_of = |sample: u64| core.samples_to_beats(sample);
        let lane_beats_values = |kind: ClipControllerKind| {
            core.clip_controller_events_lane(track_id, 0, kind)
                .iter()
                .map(|event| {
                    assert_eq!(event.track_id, track_id);
                    assert_eq!(event.region_id, 0, "lanes are track-scoped");
                    (beat_of(event.sample), event.value)
                })
                .collect::<Vec<_>>()
        };
        let bend_lane = lane_beats_values(ClipControllerKind::PitchBend);
        assert_eq!(bend_lane.len(), 2);
        assert!((bend_lane[0].0 - 0.0).abs() < 1.0e-3 && bend_lane[0].1 == 0);
        assert!((bend_lane[1].0 - 1.5).abs() < 1.0e-3 && bend_lane[1].1 == 4096);
        let cc1_lane = lane_beats_values(ClipControllerKind::Cc { number: 1 });
        assert_eq!(cc1_lane.len(), 2);
        assert!((cc1_lane[0].0 - 0.0).abs() < 1.0e-3 && cc1_lane[0].1 == 42);
        assert!((cc1_lane[1].0 - 1.5).abs() < 1.0e-3 && cc1_lane[1].1 == 43);
        let cc11_lane = lane_beats_values(ClipControllerKind::Cc { number: 11 });
        assert_eq!(cc11_lane.len(), 1);
        assert!((cc11_lane[0].0 - 1.0).abs() < 1.0e-3 && cc11_lane[0].1 == 99);

        // The lanes persist: the saved document carries all five rows.
        let document = core
            .build_project_document_v2("controller-import", 120.0)
            .expect("document must build");
        assert_eq!(document.clip_controller_events.len(), 5);
        assert!(
            document
                .clip_controller_events
                .iter()
                .all(|event| event.track_id == track_id && event.region_id == 0)
        );

        let _ = std::fs::remove_file(&path);
    }

    /// Undo semantics truth (see the module header): F5 lanes are not
    /// recorded in native undo or the MIDI sidecar, so the import's
    /// single Undo removes tracks/notes/maps but NOT the mirror lane
    /// rows. The stranded rows are filtered out of saved documents
    /// (their track is gone) and reattach on redo. This test asserts
    /// exactly that — it must be updated if/when lanes ever become
    /// undo-recorded, not before.
    #[test]
    fn midi_import_controller_lanes_survive_undo_in_mirror_but_not_in_document() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let path = temp_path("controllers-undo.mid");
        std::fs::write(&path, smf_with_controllers()).expect("fixture must write");
        let report = core
            .import_midi_file(path.to_str().unwrap())
            .expect("MIDI import must succeed");
        assert_eq!(report.controllers_written, 5);
        let track_id = imported_track_id(&core, "Lead");
        let undo_before = core.undo_depth();
        assert_eq!(undo_before, 1, "one undo entry for the whole import");

        core.undo();
        let notes_after_undo: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON after undo");
        assert!(
            notes_after_undo.as_array().is_some_and(|notes| notes.is_empty()),
            "one undo removes the imported notes: {notes_after_undo}"
        );
        assert!(
            layout_tracks(&core)
                .as_array()
                .is_none_or(|tracks| tracks.iter().all(|track| {
                    track.get("name").and_then(serde_json::Value::as_str) != Some("Lead")
                })),
            "one undo removes the imported track"
        );
        // Mirror truth: the lane rows remain, keyed to the dead track.
        let mirror: serde_json::Value =
            serde_json::from_str(&core.clip_controller_events_json()).expect("mirror JSON");
        let stranded = mirror
            .as_array()
            .expect("mirror array")
            .iter()
            .filter(|event| event["track_id"] == track_id)
            .count();
        assert_eq!(
            stranded, 5,
            "lanes are NOT rolled back by undo (mirror swaps sit outside native undo)"
        );
        // Document truth: save-time assembly filters rows for gone tracks.
        let document = core
            .build_project_document_v2("controller-undo", 120.0)
            .expect("document must build");
        assert!(
            document.clip_controller_events.is_empty(),
            "stranded lanes must not reach a saved document: {:?}",
            document.clip_controller_events
        );

        core.redo();
        let notes_after_redo: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON after redo");
        assert_eq!(notes_after_redo.as_array().map(Vec::len), Some(2));
        // Redo restores the native track under its original id, so the
        // intact mirror rows are live again and save-valid.
        assert_eq!(imported_track_id(&core, "Lead"), track_id);
        let document = core
            .build_project_document_v2("controller-redo", 120.0)
            .expect("document must build");
        assert_eq!(
            document.clip_controller_events.len(),
            5,
            "redo reattaches the imported lanes: {:?}",
            document.clip_controller_events
        );

        let _ = std::fs::remove_file(&path);
    }

    /// The abort path's lane cleanup mechanism: `fail` restores the
    /// pre-import mirror snapshot. A mid-transaction abort after lane
    /// writes cannot be forced through the public import surface
    /// (lane writes degrade per-lane and never fail the import), so
    /// this pins the snapshot/restore round-trip the abort relies on.
    #[test]
    fn controller_mirror_snapshot_restores_after_mutation() {
        use crate::project_contracts::ClipControllerEventContract;
        use crate::project_contracts::ClipControllerKind;
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let path = temp_path("snapshot.mid");
        std::fs::write(&path, smf_two_notes()).expect("fixture must write");
        core.import_midi_file(path.to_str().unwrap())
            .expect("MIDI import must succeed");
        let track_id = imported_track_id(&core, "Lead");
        assert!(core.set_clip_controller_events(
            track_id,
            0,
            ClipControllerKind::Cc { number: 7 },
            vec![ClipControllerEventContract {
                track_id,
                region_id: 0,
                kind: ClipControllerKind::Cc { number: 7 },
                sample: 0,
                value: 90,
            }],
        ));
        let snapshot = core.clip_controller_events_json();

        assert!(core.set_clip_controller_events(
            track_id,
            0,
            ClipControllerKind::Cc { number: 7 },
            vec![ClipControllerEventContract {
                track_id,
                region_id: 0,
                kind: ClipControllerKind::Cc { number: 7 },
                sample: 100,
                value: 91,
            }],
        ));
        assert!(core.restore_clip_controller_events_json(&snapshot));
        let lane = core.clip_controller_events_lane(track_id, 0, ClipControllerKind::Cc { number: 7 });
        assert_eq!(lane.len(), 1);
        assert_eq!(lane[0].sample, 0);
        assert_eq!(lane[0].value, 90);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn plan_lanes_drops_out_of_range_dedupes_last_wins() {
        use crate::project_contracts::ClipControllerKind;
        let at = |start_beat: f64, kind, value| ImportBeatController {
            start_beat,
            kind,
            value,
        };
        let controllers = vec![
            at(0.0, ClipControllerKind::PitchBend, 8191),
            at(0.0, ClipControllerKind::PitchBend, -8192), // same sample: last wins
            at(1.0, ClipControllerKind::PitchBend, 8192),  // drop: bend too high
            at(1.0, ClipControllerKind::PitchBend, -8193), // drop: bend too low
            at(1.0, ClipControllerKind::PitchBend, 100),
            at(0.0, ClipControllerKind::Cc { number: 7 }, 127),
            at(0.0, ClipControllerKind::Cc { number: 7 }, 128), // drop: CC value
            at(0.0, ClipControllerKind::Cc { number: 128 }, 1), // drop: CC number
            at(-1.0, ClipControllerKind::Cc { number: 7 }, 1),  // drop: negative beat
            at(f64::NAN, ClipControllerKind::Cc { number: 7 }, 1), // drop: NaN beat
        ];
        let planned = plan_import_controller_lanes(&controllers, &|beat| (beat * 1000.0) as u64);
        assert_eq!(planned.dropped_out_of_range, 6);
        assert_eq!(planned.dropped_lane_cap, 0);
        assert_eq!(
            planned.lanes,
            vec![
                (
                    ClipControllerKind::PitchBend,
                    vec![(0, -8192), (1000, 100)]
                ),
                (ClipControllerKind::Cc { number: 7 }, vec![(0, 127)]),
            ]
        );
    }

    #[test]
    fn plan_lanes_skips_lane_over_the_per_lane_cap_whole() {
        use crate::project_contracts::ClipControllerKind;
        let cap = crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS_PER_LANE;
        let mut controllers: Vec<ImportBeatController> = (0..=cap)
            .map(|index| ImportBeatController {
                start_beat: index as f64,
                kind: ClipControllerKind::Cc { number: 7 },
                value: 1,
            })
            .collect();
        controllers.push(ImportBeatController {
            start_beat: 0.0,
            kind: ClipControllerKind::PitchBend,
            value: 5,
        });
        let planned = plan_import_controller_lanes(&controllers, &|beat| beat as u64);
        assert_eq!(planned.dropped_out_of_range, 0);
        assert_eq!(
            planned.dropped_lane_cap,
            cap + 1,
            "the oversize CC lane is skipped whole, like the setter refuses it"
        );
        assert_eq!(
            planned.lanes,
            vec![(ClipControllerKind::PitchBend, vec![(0, 5)])],
            "other lanes still import"
        );
    }
