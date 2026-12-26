

    #[test]
    fn midi_cycle_two_passes_register_lane_takes_without_segments_or_playback_effect() {
        // Blocker-map pin (see the session docs): until note-level
        // comp filtering exists, a two-pass MIDI cycle commit must
        // leave the comp registry untouched — no take, no segment
        // playback would ignore — and the folded lane stays the one
        // undo step it is today.
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, beat) = cycle_fixture(&core);
        let span = cycle_end - cycle_start;
        let depth_before = core.undo_depth();
        let comping_before: crate::comping::CompingOrchestrator =
            serde_json::from_str(&core.comping_snapshot_json()).expect("comping snapshot");

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &[track],
                cycle_start,
                None,
                None,
                Some((cycle_start, cycle_end)),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");

        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "b00100"),
                    packet(host_at(&core, beat), "903c5a"),
                    packet(host_at(&core, 2 * beat), "803c00"),
                    packet(host_at(&core, span + beat), "903e46"),
                    packet(host_at(&core, span + 2 * beat), "803e00"),
                ],
            ),
            4
        );

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 2);
        assert_eq!(diagnostic["passes"], 2);
        assert_eq!(core.undo_depth(), depth_before + 1);

        // Folded lane unchanged. Batch 420 foundation: the two
        // passes DO register lane takes now (tagged notes), but with
        // no segments — so no active take resolves anywhere in the
        // cycle span and playback is unchanged (no fake comp: the
        // note filter is the remaining increment).
        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 2);
        for note in &landed {
            assert_eq!(note.region_id, 0, "folded lane stays track-scoped");
            assert_eq!(note.start_sample, cycle_start + beat);
        }
        assert_ne!(landed[0].take_id, landed[1].take_id, "pass tags differ");
        let comping_after: crate::comping::CompingOrchestrator =
            serde_json::from_str(&core.comping_snapshot_json()).expect("comping snapshot");
        assert_eq!(comping_after.takes.len(), 2, "one lane take per pass");
        assert!(
            comping_after.takes.iter().all(|take| take.lane
                && take.regions.len() == 1
                && take.regions[0].region_id == 0
                && take.regions[0].track_id == track),
            "lane takes bind the track lane only: {:?}",
            comping_after.takes
        );
        assert!(
            comping_after.current_comp.is_empty(),
            "foundation registers takes only — no segments, no fake comp"
        );
        assert_eq!(core.resolve_comp_at(cycle_start + beat), (0, 0));

        core.undo();
        assert!(notes_on(&core, track).is_empty(), "one undo removes every pass");
        let comping_undone: crate::comping::CompingOrchestrator =
            serde_json::from_str(&core.comping_snapshot_json()).expect("comping snapshot");
        assert_eq!(comping_undone, comping_before);
    }

    #[test]
    fn midi_cycle_punch_drops_pre_punch_notes_on_every_pass() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, beat) = cycle_fixture(&core);
        let span = cycle_end - cycle_start;
        let half = beat / 2;
        let depth_before = core.undo_depth();

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &[track],
                cycle_start,
                Some(cycle_start + beat),
                Some(cycle_start + 3 * beat),
                Some((cycle_start, cycle_end)),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");

        // Each pass plays: note 60 entirely before punch-in (dropped),
        // note 62 inside the punch window (kept), note 64 after
        // punch-out (dropped). Feed pass 0 first and confirm punch-out
        // did NOT auto-stop the cycling take.
        let mut packets = vec![packet(BASE_HOST_TIME, "b00100")];
        for pass in [0u64, span] {
            packets.extend([
                packet(host_at(&core, pass), "903c5a"),
                packet(host_at(&core, pass + half), "803c00"),
                packet(host_at(&core, pass + 2 * beat), "903e46"),
                packet(host_at(&core, pass + 2 * beat + half), "803e00"),
                packet(host_at(&core, pass + 3 * beat + half), "90405a"),
                packet(host_at(&core, pass + 3 * beat + half + half), "804000"),
            ]);
            feed(&core, packets.clone());
            packets.clear();
            assert!(
                core.midi_recording_active(),
                "cycle+punch keeps cycling past punch-out"
            );
            assert!(
                !core.midi_recording_auto_stop_requested(),
                "punch-out must not auto-stop a cycling take"
            );
        }

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 2);
        assert_eq!(diagnostic["passes"], 2);
        assert_eq!(core.undo_depth(), depth_before + 1);

        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 2, "only the in-punch note of each pass lands");
        for note in &landed {
            assert_eq!(note.pitch, 62);
            assert_eq!(note.start_sample, cycle_start + 2 * beat);
            assert_eq!(note.length_samples, half);
        }

        core.undo();
        assert!(notes_on(&core, track).is_empty(), "one undo removes every pass");
    }

    #[test]
    fn midi_cycle_open_note_closes_at_pass_end() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, beat) = cycle_fixture(&core);
        let span = cycle_end - cycle_start;

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &[track],
                cycle_start,
                None,
                None,
                Some((cycle_start, cycle_end)),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");

        // Note-on one beat before the cycle end, note-off one beat into
        // the next pass: the note must close at the pass end, not bleed
        // across the wrap.
        feed(
            &core,
            vec![
                packet(BASE_HOST_TIME, "b00100"),
                packet(host_at(&core, span - beat), "903c5a"),
                packet(host_at(&core, span + beat), "803c00"),
            ],
        );
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["committed_notes"], 1);
        assert_eq!(diagnostic["passes"], 2);

        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 1);
        assert_eq!(landed[0].pitch, 60);
        assert_eq!(landed[0].start_sample, cycle_end - beat);
        assert_eq!(
            landed[0].length_samples, beat,
            "held note closes at the pass end (cycle end)"
        );
    }

    #[test]
    fn midi_cycle_empty_capture_is_noop_without_undo() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, _beat) = cycle_fixture(&core);
        let depth_before = core.undo_depth();

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &[track],
                cycle_start,
                None,
                None,
                Some((cycle_start, cycle_end)),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 0);
        assert_eq!(diagnostic["passes"], 1);
        assert_eq!(core.undo_depth(), depth_before);
        assert_eq!(core.midi_notes_json(), "[]");
    }

    #[test]
    fn midi_punch_out_without_cycle_still_auto_stops() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, _cycle_end, beat) = cycle_fixture(&core);

        // The legacy tracks entry (no cycle): punch-out auto-stop is
        // unchanged from the single-pass behavior.
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_diagnostic_json(
                &[track],
                cycle_start,
                None,
                Some(cycle_start + 2 * beat),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert!(diagnostic.get("cycle_start").is_none());

        feed(
            &core,
            vec![
                packet(BASE_HOST_TIME, "b00100"),
                packet(host_at(&core, beat), "903c5a"),
                packet(host_at(&core, 3 * beat), "b00100"),
            ],
        );
        assert!(core.midi_recording_auto_stop_requested());
        assert!(core.stop_midi_recording(true));
    }

    #[test]
    fn live_audition_monitor_gating_auto_in_off() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let note_on = [0x90, 60, 90];

        // Auto (the engine default) with the track neither armed nor
        // recording: refused, nothing queued.
        assert_eq!(core.track_input_monitor_mode(track), Some(0));
        assert!(!core.enqueue_live_midi_audition(track, &note_on));
        assert_eq!(core.live_midi_audition_pending(), 0);

        // Auto + armed: admitted.
        assert!(core.set_track_armed(track, true));
        assert!(core.enqueue_live_midi_audition(track, &note_on));
        assert_eq!(core.live_midi_audition_pending(), 1);

        // Off refuses even while armed; In admits even while unarmed.
        assert!(core.set_track_input_monitor_mode(track, 2));
        assert!(!core.enqueue_live_midi_audition(track, &note_on));
        assert_eq!(core.live_midi_audition_pending(), 1);
        assert!(core.set_track_armed(track, false));
        assert!(core.set_track_input_monitor_mode(track, 1));
        assert!(core.enqueue_live_midi_audition(track, &note_on));
        assert_eq!(core.live_midi_audition_pending(), 2);

        // A non-MIDI track and a missing track never audition.
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        assert!(!core.enqueue_live_midi_audition(audio, &note_on));
        assert!(!core.enqueue_live_midi_audition(999_999, &note_on));
        assert_eq!(core.live_midi_audition_pending(), 2);
    }

    #[test]
    fn live_audition_feed_decodes_notes_cc_and_pitchbend() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        assert!(core.set_track_input_monitor_mode(track, 1));

        // Note-on, CC 1, pitchbend, note-off, and a running-status
        // second note-on in one packet (explicit status first).
        let packets = serde_json::json!([
            {"source_unique_id": 9, "host_time": BASE_HOST_TIME, "data_hex": "903c5a"},
            {"source_unique_id": 9, "host_time": BASE_HOST_TIME, "data_hex": "b10140"},
            {"source_unique_id": 9, "host_time": BASE_HOST_TIME, "data_hex": "e00040"},
            {"source_unique_id": 9, "host_time": BASE_HOST_TIME, "data_hex": "803c00"},
            {"source_unique_id": 9, "host_time": BASE_HOST_TIME, "data_hex": "903c5a3e46"},
        ])
        .to_string();
        assert_eq!(core.feed_live_midi_audition_json(&packets, track), 6);
        assert_eq!(core.live_midi_audition_pending(), 6);

        // Malformed wire bytes never reach the queue.
        assert!(!core.enqueue_live_midi_audition(track, &[0x90, 60]));
        assert!(!core.enqueue_live_midi_audition(track, &[0xf8, 0, 0]));
        assert!(!core.enqueue_live_midi_audition(track, &[0x90, 200, 90]));
        assert_eq!(core.live_midi_audition_pending(), 6);
    }

    #[test]
    fn live_audition_all_notes_off_bypasses_monitor_gate() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        // Off silences notes but a release must still land, so a held
        // note cannot stick when the monitor flips off mid-note.
        assert!(core.set_track_input_monitor_mode(track, 2));
        assert!(!core.enqueue_live_midi_audition(track, &[0x90, 60, 90]));
        assert!(core.enqueue_live_midi_all_notes_off(track));
        assert_eq!(core.live_midi_audition_pending(), 1);
    }
