
    use super::*;

    const BASE_HOST_TIME: u64 = 1_000_000_000;
    const QUARTER_SECOND_NS: u64 = 250_000_000;

    fn packet(host_time: u64, data_hex: &str) -> serde_json::Value {
        serde_json::json!({
            "source_unique_id": 7,
            "host_time": host_time,
            "data_hex": data_hex,
        })
    }

    fn feed(core: &HirariCore, packets: Vec<serde_json::Value>) -> usize {
        core.append_midi_recording_input_json(&serde_json::Value::Array(packets).to_string())
    }

    fn notes_on(core: &HirariCore, track_id: u32) -> Vec<MidiNoteContract> {
        serde_json::from_str::<Vec<MidiNoteContract>>(&core.midi_notes_json())
            .expect("MIDI notes JSON must parse")
            .into_iter()
            .filter(|note| note.track_id == track_id)
            .collect()
    }

    #[test]
    fn midi_recording_commits_notes_as_one_undo_step() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(4.0);
        core.set_playhead(start);
        let sample_rate = core.get_sample_rate();
        assert!(sample_rate > 0.0);
        let depth_before = core.undo_depth();

        assert!(core.start_midi_recording(track));
        assert!(core.midi_recording_active());
        // A second start while active is refused, not a re-origin.
        assert!(!core.start_midi_recording(track));

        // Note 60 (velocity 90) for a quarter second, then note 64
        // (velocity 70) left open to be closed at stop.
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "903c5a"),
                    packet(BASE_HOST_TIME + QUARTER_SECOND_NS, "803c00"),
                    packet(BASE_HOST_TIME + 2 * QUARTER_SECOND_NS, "904046"),
                ],
            ),
            3
        );
        assert_eq!(core.midi_recording_captured_notes(), 1);

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 2);
        assert!(!core.midi_recording_active());
        assert_eq!(core.midi_recording_last_committed_notes(), 2);
        assert_eq!(core.undo_depth(), depth_before + 1);

        let expected_quarter = (sample_rate * 0.25).round() as u64;
        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 2);
        assert_eq!(landed[0].pitch, 60);
        assert_eq!(landed[0].velocity, 90);
        assert_eq!(landed[0].start_sample, start);
        assert_eq!(landed[0].length_samples, expected_quarter);
        assert_eq!(landed[1].pitch, 64);
        assert_eq!(landed[1].velocity, 70);
        assert_eq!(landed[1].start_sample, start + 2 * expected_quarter);
        assert_eq!(landed[1].length_samples, 1);

        core.undo();
        assert!(notes_on(&core, track).is_empty(), "one undo removes the take");
        assert_eq!(core.midi_notes_json(), "[]");
    }

    #[test]
    fn midi_recording_empty_capture_is_noop_without_undo() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let depth_before = core.undo_depth();

        assert!(core.start_midi_recording(track));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 0);
        assert_eq!(core.undo_depth(), depth_before);
        assert_eq!(core.midi_notes_json(), "[]");

        // Discard path: fed notes never land and record no undo entry.
        assert!(core.start_midi_recording(track));
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "903c5a"),
                    packet(BASE_HOST_TIME + QUARTER_SECOND_NS, "803c00"),
                ],
            ),
            2
        );
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(false))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["discarded"], true);
        assert_eq!(diagnostic["committed_notes"], 0);
        assert_eq!(core.undo_depth(), depth_before);
        assert_eq!(core.midi_notes_json(), "[]");

        // Stopping with nothing active is a named refusal, not a panic.
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["code"], "midi_recording_inactive");
    }

    #[test]
    fn midi_recording_refuses_wrong_kind_missing_and_frozen_tracks() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.start_midi_recording_diagnostic_json(audio))
                .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "midi_recording_track_not_midi");
        assert!(!core.midi_recording_active());

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.start_midi_recording_diagnostic_json(999_999))
                .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["code"], "midi_recording_track_not_found");

        // Frozen is the track edit-lock the layout carries: recording
        // onto a frozen MIDI track is refused by name.
        let frozen = core.add_midi_track();
        assert_ne!(frozen, 0);
        assert!(core.freeze_track_to_project_end(frozen));
        assert!(core.is_track_frozen(frozen));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.start_midi_recording_diagnostic_json(frozen))
                .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["code"], "midi_recording_track_frozen");
        assert!(!core.midi_recording_active());
    }

    #[test]
    fn midi_recording_punch_drops_pre_punch_notes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(4.0);
        let sample_rate = core.get_sample_rate();
        let punch_in = start + (sample_rate * 0.5).round() as u64;
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_diagnostic_json(
                &[track],
                start,
                Some(punch_in),
                None,
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");

        // Note 60 entirely before the punch: dropped. Note 62 after
        // the punch: kept at its played position.
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "903c5a"),
                    packet(BASE_HOST_TIME + QUARTER_SECOND_NS, "803c00"),
                    packet(BASE_HOST_TIME + 3 * QUARTER_SECOND_NS, "903e46"),
                    packet(BASE_HOST_TIME + 4 * QUARTER_SECOND_NS, "803e00"),
                ],
            ),
            4
        );
        assert!(core.stop_midi_recording(true));
        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 1);
        assert_eq!(landed[0].pitch, 62);
        assert_eq!(
            landed[0].start_sample,
            start + (sample_rate * 0.75).round() as u64
        );
    }

    /// One off-grid take played 60ms into a 16th grid cell; returns
    /// the core plus the played (unquantized) start and grid size so
    /// each strength case asserts against the `quantize_track_midi`
    /// formula recomputed here.
    fn quantize_fixture() -> (HirariCore, u32, u64, u64, u64) {
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(4.0);
        core.set_playhead(start);
        assert!(core.start_midi_recording(track));
        let sample_rate = core.get_sample_rate();
        // A CC packet at BASE anchors the synthetic host-time origin;
        // without it the first note packet would adopt the origin and
        // the 60ms offset would collapse to zero.
        assert_eq!(feed(&core, vec![packet(BASE_HOST_TIME, "b00100")]), 0);
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME + 60_000_000, "903c5a"),
                    packet(BASE_HOST_TIME + 160_000_000, "803c00"),
                ],
            ),
            2
        );
        let played_start =
            start + (60_000_000.0 * sample_rate / 1_000_000_000.0).round() as u64;
        let grid = core.beats_to_samples(0.25);
        assert_ne!(played_start % grid, 0, "fixture note must start off-grid");
        (core, track, start, played_start, grid)
    }

    #[test]
    fn midi_recording_input_quantize_full_strength_snaps_in_one_undo() {
        let _guard = crate::tests::native_engine_test_guard();
        let (core, track, _start, played_start, grid) = quantize_fixture();
        let depth_before = core.undo_depth();
        let target = ((played_start as f64 / grid as f64).round() * grid as f64) as u64;

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.stop_midi_recording_quantized_diagnostic_json(true, 0.25, 1.0),
        )
        .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["quantized"], true);
        assert_eq!(diagnostic["committed_notes"], 1);
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "quantized commit is still one undo step"
        );

        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 1);
        assert_eq!(landed[0].start_sample, target);
        assert_eq!(landed[0].start_sample % grid, 0, "note lands on the grid");
        assert_ne!(landed[0].start_sample, played_start);
        // Quantize moves starts only; the played length is preserved.
        let sample_rate = core.get_sample_rate();
        assert_eq!(
            landed[0].length_samples,
            (100_000_000.0 * sample_rate / 1_000_000_000.0).round() as u64
        );

        core.undo();
        assert!(notes_on(&core, track).is_empty(), "one undo removes the take");
    }

    #[test]
    fn midi_recording_input_quantize_partial_strength_moves_proportionally() {
        let _guard = crate::tests::native_engine_test_guard();
        let (core, track, _start, played_start, grid) = quantize_fixture();
        let target = ((played_start as f64 / grid as f64).round() * grid as f64) as u64;
        let expected =
            (played_start as f64 + (target as f64 - played_start as f64) * 0.5).round() as u64;
        assert_ne!(expected, played_start);
        assert_ne!(expected, target);

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.stop_midi_recording_quantized_diagnostic_json(true, 0.25, 0.5),
        )
        .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["quantized"], true);

        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 1);
        assert_eq!(landed[0].start_sample, expected);
    }

    #[test]
    fn midi_recording_input_quantize_invalid_params_refuse_without_consuming() {
        let _guard = crate::tests::native_engine_test_guard();
        let (core, track, _start, played_start, _grid) = quantize_fixture();

        for (grid_beats, strength) in [(0.25f32, 1.5f32), (0.0, 1.0)] {
            let diagnostic: serde_json::Value = serde_json::from_str(
                &core.stop_midi_recording_quantized_diagnostic_json(
                    true, grid_beats, strength,
                ),
            )
            .expect("stop diagnostic must be JSON");
            assert_eq!(diagnostic["ok"], false, "diagnostic: {diagnostic}");
            assert_eq!(diagnostic["code"], "midi_recording_quantize_invalid");
            assert!(
                core.midi_recording_active(),
                "refusal must leave the take recordable"
            );
        }

        // The same take still commits unquantized afterwards.
        assert!(core.stop_midi_recording(true));
        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 1);
        assert_eq!(landed[0].start_sample, played_start);
    }

    /// Host timestamp `offset_samples` after the synthetic origin. The
    /// offsets used below are whole fractions of a second at the
    /// fixture rate, so the ns<->sample round trip is exact.
    fn host_at(core: &HirariCore, offset_samples: u64) -> u64 {
        BASE_HOST_TIME
            + (offset_samples as f64 * 1_000_000_000.0 / core.get_sample_rate()).round() as u64
    }

    /// `(cycle_start, cycle_end, one_beat_samples)` for a 4-beat cycle
    /// starting at beat 4 under the fixture's constant tempo.
    fn cycle_fixture(core: &HirariCore) -> (u64, u64, u64) {
        let cycle_start = core.beats_to_samples(4.0);
        let cycle_end = core.beats_to_samples(8.0);
        let beat = (cycle_end - cycle_start) / 4;
        assert!(beat > 0 && (cycle_end - cycle_start) % 4 == 0);
        (cycle_start, cycle_end, beat)
    }

    #[test]
    fn midi_cycle_recording_folds_two_passes_into_one_undo_step() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, beat) = cycle_fixture(&core);
        let span = cycle_end - cycle_start;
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
        assert_eq!(diagnostic["cycle_start"], cycle_start);
        assert_eq!(diagnostic["cycle_end"], cycle_end);

        // Pass 0: note 60 (velocity 90) one beat in. Pass 1: note 62 at
        // the same folded position plus note 60 again at a different
        // velocity — the passes land folded onto one lane.
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "b00100"),
                    packet(host_at(&core, beat), "903c5a"),
                    packet(host_at(&core, 2 * beat), "803c00"),
                    packet(host_at(&core, span + beat), "903e46"),
                    packet(host_at(&core, span + 2 * beat), "803e00"),
                    packet(host_at(&core, span + beat), "903c64"),
                    packet(host_at(&core, span + 2 * beat), "803c00"),
                ],
            ),
            6
        );
        assert!(core.midi_recording_active());
        assert!(!core.midi_recording_auto_stop_requested());

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 3);
        assert_eq!(diagnostic["passes"], 2);
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "all cycle passes land in one undo step"
        );

        let mut landed = notes_on(&core, track);
        landed.sort_by_key(|note| (note.pitch, note.velocity));
        assert_eq!(landed.len(), 3);
        for note in &landed {
            assert_eq!(note.region_id, 0, "folded lane stays track-scoped");
            assert_eq!(note.start_sample, cycle_start + beat, "pass folds modulo cycle");
            assert_eq!(note.length_samples, beat);
        }
        assert_eq!(
            landed
                .iter()
                .map(|note| (note.pitch, note.velocity))
                .collect::<Vec<_>>(),
            vec![(60, 90), (60, 100), (62, 70)],
            "both passes keep their own notes at the folded position"
        );

        core.undo();
        assert!(
            notes_on(&core, track).is_empty(),
            "one undo removes every pass"
        );
    }

    #[test]
    fn midi_cycle_recording_stamps_lane_takes_and_undo_removes_them() {
        // Batch 420 foundation: a two-pass cycle commit stamps each
        // note with its pass's lane take id and registers one lane
        // take per pass; the recording's single undo removes notes
        // and takes together (comping bundles at the same depth),
        // and redo restores both. Playback is unchanged (no filter
        // yet — registration alone is inaudible by design).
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
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "b00100"),
                    packet(host_at(&core, beat), "903c5a"),
                    packet(host_at(&core, 2 * beat), "803c00"),
                    packet(host_at(&core, span + beat), "903e46"),
                    packet(host_at(&core, 2 * beat + span), "803e00"),
                    packet(host_at(&core, span + beat), "903c64"),
                    packet(host_at(&core, 2 * beat + span), "803c00"),
                ],
            ),
            6
        );
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["passes"], 2, "diagnostic: {diagnostic}");

        let comp: serde_json::Value =
            serde_json::from_str(&core.comping_snapshot_json()).unwrap();
        let takes = comp["takes"].as_array().expect("takes array");
        assert_eq!(takes.len(), 2, "one lane take per pass: {takes:?}");
        assert!(takes.iter().all(|take| take["lane"] == true));
        assert!(takes
            .iter()
            .all(|take| take["regions"][0]["region_id"] == 0
                && take["regions"][0]["track_id"] == track as u64));
        assert!(
            comp["current_comp"].as_array().is_some_and(|s| s.is_empty()),
            "foundation registers takes only — no segments yet: {comp}"
        );

        let mut landed = notes_on(&core, track);
        landed.sort_by_key(|note| (note.pitch, note.velocity));
        assert_eq!(landed.len(), 3);
        let pass0_take = landed
            .iter()
            .find(|note| note.pitch == 60 && note.velocity == 90)
            .expect("pass-0 note")
            .take_id;
        let pass1_notes: Vec<u32> = landed
            .iter()
            .filter(|note| (note.pitch == 62 && note.velocity == 70)
                || (note.pitch == 60 && note.velocity == 100))
            .map(|note| note.take_id)
            .collect();
        assert_ne!(pass0_take, 0, "pass-0 note must be tagged");
        assert!(
            pass1_notes.iter().all(|id| *id != 0 && *id != pass0_take),
            "pass-1 notes share one distinct take id: {pass1_notes:?}"
        );
        assert_eq!(
            takes
                .iter()
                .map(|take| take["id"].as_u64().unwrap() as u32)
                .collect::<std::collections::HashSet<_>>(),
            std::collections::HashSet::from([pass0_take, pass1_notes[0]]),
            "registry ids match the note tags"
        );

        core.undo();
        assert!(notes_on(&core, track).is_empty(), "undo removes the notes");
        let comp: serde_json::Value =
            serde_json::from_str(&core.comping_snapshot_json()).unwrap();
        assert_eq!(
            comp["takes"].as_array().unwrap().len(),
            0,
            "one undo removes the lane takes with the recording: {comp}"
        );

        core.redo();
        assert_eq!(notes_on(&core, track).len(), 3, "redo restores the notes");
        let comp: serde_json::Value =
            serde_json::from_str(&core.comping_snapshot_json()).unwrap();
        assert_eq!(
            comp["takes"].as_array().unwrap().len(),
            2,
            "redo restores the lane takes: {comp}"
        );
    }


    #[test]
    fn midi_comp_filter_mutes_other_passes_after_take_selection() {
        // Batch 421 step 2: with no lane segments every pass plays
        // (folded behavior). Selecting a lane take segments its span;
        // the next publish then schedules only that pass's notes,
        // while authoring metadata keeps every note.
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
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "b00100"),
                    packet(host_at(&core, beat), "903c5a"),
                    packet(host_at(&core, 2 * beat), "803c00"),
                    packet(host_at(&core, span + beat), "903e46"),
                    packet(host_at(&core, 2 * beat + span), "803e00"),
                    packet(host_at(&core, span + beat), "903c64"),
                    packet(host_at(&core, 2 * beat + span), "803c00"),
                ],
            ),
            6
        );
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["passes"], 2, "diagnostic: {diagnostic}");

        let audible_count = |core: &HirariCore| core.midi_notes_snapshot().len() / 10;
        assert_eq!(audible_count(&core), 3, "no segments yet: every pass plays");

        let landed = notes_on(&core, track);
        let pass0_take = landed
            .iter()
            .find(|note| note.pitch == 60 && note.velocity == 90)
            .expect("pass-0 note")
            .take_id;
        let pass1_take = landed
            .iter()
            .find(|note| note.pitch == 62)
            .expect("pass-1 note")
            .take_id;
        assert_ne!(pass0_take, 0);
        assert_ne!(pass1_take, pass0_take);

        // Select pass 1 (creates the full-span segment), republish.
        assert!(core.select_comp_take(pass1_take));
        assert!(core.replace_midi_note_contracts(notes_on(&core, track), false));
        assert_eq!(audible_count(&core), 2, "only pass-1 notes schedule");
        assert_eq!(
            notes_on(&core, track).len(),
            3,
            "authoring metadata keeps every pass"
        );

        // Select pass 0 instead: republish flips the audible set.
        assert!(core.select_comp_take(pass0_take));
        assert!(core.replace_midi_note_contracts(notes_on(&core, track), false));
        assert_eq!(audible_count(&core), 1, "only the pass-0 note schedules");

        // Pure helper table (same rules, no engine round-trip).
        let comp: crate::comping::CompingOrchestrator = serde_json::from_str(
            &core.comping_snapshot_json(),
        )
        .expect("comp snapshot parses");
        let note = |take_id: u32, region_id: u32, start: u64| {
            let mut n = notes_on(&core, track)[0].clone();
            n.take_id = take_id;
            n.region_id = region_id;
            n.start_sample = start;
            n
        };
        let at = cycle_start + beat;
        assert!(super::midi_note_audible_under_comp(&note(0, 0, at), &comp), "untagged plays");
        assert!(!super::midi_note_audible_under_comp(&note(pass1_take, 0, at), &comp), "other pass muted");
        assert!(super::midi_note_audible_under_comp(&note(pass0_take, 0, at), &comp), "selected pass plays");
        assert!(
            super::midi_note_audible_under_comp(&note(pass1_take, 5, at), &comp),
            "region-owned notes are never lane-filtered"
        );
        assert!(
            super::midi_note_audible_under_comp(&note(pass1_take, 0, at + span + 1_000), &comp),
            "outside every lane segment: plays"
        );
    }

    #[test]
    fn midi_cycle_pass_buckets_partition_completed_notes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, beat) = cycle_fixture(&core);
        let span = cycle_end - cycle_start;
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

        // Pass 0: note 60. Pass 1: note 62, then note 60 at another
        // velocity (the existing two-pass fixture's shape).
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "b00100"),
                    packet(host_at(&core, beat), "903c5a"),
                    packet(host_at(&core, 2 * beat), "803c00"),
                    packet(host_at(&core, span + beat), "903e46"),
                    packet(host_at(&core, span + 2 * beat), "803e00"),
                    packet(host_at(&core, span + beat), "903c64"),
                    packet(host_at(&core, span + 2 * beat), "803c00"),
                ],
            ),
            6
        );

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 3);
        assert_eq!(diagnostic["passes"], 2);
        assert_eq!(core.undo_depth(), depth_before + 1);

        // The retained buckets partition the folded commit by pass in
        // completion order, index-aligned with the committed notes.
        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 3);
        let note_passes = core.midi_recording_last_committed_note_passes();
        assert_eq!(note_passes, vec![0, 1, 1]);
        assert_eq!(note_passes.len(), core.midi_recording_last_committed_notes());

        core.undo();
        assert!(notes_on(&core, track).is_empty(), "one undo removes every pass");
    }
