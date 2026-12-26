

    #[test]
    fn preroll_audio_recording_rolls_before_the_record_position() {
        let (mut app, core, track) = punch_recording_app();
        app.set_session_preroll_bars(1);
        let anchor = core.beats_to_samples(8.0);
        core.set_playhead(anchor);

        app.start_transport_recording(&core, 2).unwrap();
        assert!(core.recording_preview_active());
        assert_eq!(
            core.get_playhead(),
            core.beats_to_samples(4.0),
            "transport must roll from one bar before the record position"
        );
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("pre-roll 1 bar"),
            "feedback must name the pre-roll: {feedback}"
        );
        // One bar of discarded pre-roll audio, then the real take.
        let preroll_frames = (anchor - core.beats_to_samples(4.0)) as usize;
        core.append_recording_preview(&vec![0.5f32; (preroll_frames + 4096) * 2])
            .unwrap();

        let (start_beat, frames) = finish_and_place(&mut app, &core, track);
        assert_eq!(start_beat, 8.0, "take must open at the record position");
        assert_eq!(frames, 4096, "pre-roll audio must not land in the take");
        app.set_session_preroll_bars(0);
    }

    #[test]
    fn preroll_punch_recording_opens_take_at_punch_in_not_preroll_start() {
        let (mut app, core, track) = punch_recording_app();
        app.set_session_preroll_bars(1);
        let punch_in = core.beats_to_samples(8.0);
        let punch_out = core.beats_to_samples(12.0);
        assert!(core.set_punch_points(Some(punch_in), Some(punch_out), true));
        // Playhead exactly at punch-in: without pre-roll there is no
        // context segment at all.
        core.set_playhead(punch_in);

        app.start_transport_recording(&core, 2).unwrap();
        assert!(core.recording_preview_active());
        assert_eq!(
            core.get_playhead(),
            core.beats_to_samples(4.0),
            "transport must roll from one bar before punch-in"
        );
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("pre-roll 1 bar"),
            "feedback must name the pre-roll: {feedback}"
        );
        assert!(
            feedback.contains(&format!("punch {punch_in}..{punch_out}")),
            "feedback must still name the punch window: {feedback}"
        );
        let playback_start = core.beats_to_samples(4.0);
        let total_frames = (punch_out - playback_start) as usize + 4096;
        core.append_recording_preview(&vec![0.5f32; total_frames * 2])
            .unwrap();

        let (start_beat, frames) = finish_and_place(&mut app, &core, track);
        assert_eq!(start_beat, 8.0, "take must open at punch-in, not pre-roll");
        assert_eq!(frames, (punch_out - punch_in) as usize);
        app.set_session_preroll_bars(0);
    }

    #[test]
    fn preroll_and_count_in_combine_count_in_first_on_audio() {
        let (mut app, core, track) = punch_recording_app();
        app.precount_bars.set(1);
        app.set_session_preroll_bars(1);
        core.set_metronome_enabled(true);
        let anchor = core.beats_to_samples(8.0);
        core.set_playhead(anchor);

        app.start_transport_recording(&core, 2).unwrap();
        // Count-in bar (beats 0..4 of the leader) then pre-roll bar
        // (beats 4..8): the transport starts two bars before anchor.
        assert_eq!(core.get_playhead(), core.beats_to_samples(0.0));
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("pre-roll 1 bar"),
            "feedback must name the pre-roll: {feedback}"
        );
        let leader_frames = anchor as usize;
        core.append_recording_preview(&vec![0.5f32; (leader_frames + 4096) * 2])
            .unwrap();

        let (start_beat, frames) = finish_and_place(&mut app, &core, track);
        assert_eq!(start_beat, 8.0, "take must open at the record position");
        assert_eq!(frames, 4096, "the whole leader must be discarded");
        app.set_session_preroll_bars(0);
    }

    /// Feeds the shared CoreMIDI packet shape at sample offsets from
    /// the session origin: a dropped note one beat into the pre-roll
    /// (pitch 60) and a kept note one beat after the anchor at beat 8
    /// (pitch 62), relative to a session origin at beat 4. The leading
    /// control-change packet seeds the synthetic host-time origin at
    /// the session start (the cycle test's pattern), so offsets land
    /// on their absolute beats.
    fn preroll_midi_packets(core: &HirariCore) -> String {
        let rate = core.get_sample_rate();
        let beat = core.beats_to_samples(1.0);
        let host_at = |offset: u64| {
            1_000_000_000_u64 + (offset as f64 * 1_000_000_000.0 / rate).round() as u64
        };
        serde_json::json!([
            {"source_unique_id": 7, "host_time": host_at(0), "data_hex": "b00100"},
            {"source_unique_id": 7, "host_time": host_at(beat), "data_hex": "903c5a"},
            {"source_unique_id": 7, "host_time": host_at(2 * beat), "data_hex": "803c00"},
            {"source_unique_id": 7, "host_time": host_at(5 * beat), "data_hex": "903e46"},
            {"source_unique_id": 7, "host_time": host_at(6 * beat), "data_hex": "803e00"},
        ])
        .to_string()
    }

    fn assert_only_anchor_note_committed(core: &HirariCore, midi: u32) {
        let notes: Vec<hirari_core_bridge::project_contracts::MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON must parse");
        assert_eq!(notes.len(), 1, "pre-roll notes must be dropped: {notes:?}");
        assert_eq!(notes[0].track_id, midi);
        assert_eq!(notes[0].pitch, 62);
        assert_eq!(notes[0].start_sample, core.beats_to_samples(9.0));
    }

    #[test]
    fn midi_only_preroll_drops_notes_before_the_record_anchor() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        app.precount_bars.set(0);
        app.set_session_preroll_bars(1);
        core.set_playhead(core.beats_to_samples(8.0));

        app.start_transport_recording(&core, 0)
            .expect("MIDI-only pre-roll recording must start");
        assert!(core.midi_recording_active());
        assert_eq!(
            core.get_playhead(),
            core.beats_to_samples(4.0),
            "transport must roll from one bar before the record position"
        );
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("pre-roll 1 bar"),
            "feedback must name the pre-roll: {feedback}"
        );

        assert_eq!(
            core.append_midi_recording_input_json(&preroll_midi_packets(&core)),
            4
        );
        app.finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert_only_anchor_note_committed(&core, midi);
        app.set_session_preroll_bars(0);
    }

    #[test]
    fn midi_only_preroll_drops_notes_before_punch_in() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        app.precount_bars.set(0);
        app.set_session_preroll_bars(1);
        assert!(core.set_punch_points(
            Some(core.beats_to_samples(8.0)),
            Some(core.beats_to_samples(12.0)),
            true
        ));
        core.set_playhead(core.beats_to_samples(8.0));

        app.start_transport_recording(&core, 0)
            .expect("MIDI-only punch pre-roll recording must start");
        assert!(core.midi_recording_active());
        assert_eq!(core.get_playhead(), core.beats_to_samples(4.0));

        assert_eq!(
            core.append_midi_recording_input_json(&preroll_midi_packets(&core)),
            4
        );
        app.finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert_only_anchor_note_committed(&core, midi);
        app.set_session_preroll_bars(0);
    }

    #[test]
    fn midi_only_count_in_drops_notes_before_the_record_anchor() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        // Count-in only, click off: the start must auto-enable the
        // metronome and roll one bar early, exactly like pre-roll.
        app.precount_bars.set(1);
        app.set_session_preroll_bars(0);
        assert!(!core.is_metronome_enabled());
        core.set_playhead(core.beats_to_samples(8.0));

        app.start_transport_recording(&core, 0)
            .expect("MIDI-only count-in recording must start");
        assert!(core.midi_recording_active());
        assert!(
            core.is_metronome_enabled(),
            "a requested count-in must switch the click on"
        );
        assert!(
            app.metronome_enabled.get(),
            "the auto-enable must move the mirror like the audio path"
        );
        assert_eq!(
            core.get_playhead(),
            core.beats_to_samples(4.0),
            "transport must roll from one count-in bar before the record position"
        );
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("count-in 1 bar"),
            "feedback must name the count-in: {feedback}"
        );
        assert!(
            feedback.contains("count-in click on (metronome was off)"),
            "feedback must name the auto-enabled click: {feedback}"
        );

        assert_eq!(
            core.append_midi_recording_input_json(&preroll_midi_packets(&core)),
            4
        );
        app.finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert_only_anchor_note_committed(&core, midi);
    }

    #[test]
    fn midi_only_count_in_and_preroll_combine_count_in_first() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        // Count-in bar, then pre-roll bar: the transport starts two
        // bars before the anchor at beat 8 (the audio-path order).
        app.precount_bars.set(1);
        app.set_session_preroll_bars(1);
        core.set_metronome_enabled(true);
        core.set_playhead(core.beats_to_samples(8.0));

        app.start_transport_recording(&core, 0)
            .expect("MIDI-only count-in + pre-roll recording must start");
        assert!(core.midi_recording_active());
        assert_eq!(
            core.get_playhead(),
            core.beats_to_samples(0.0),
            "transport must roll from count-in, then pre-roll, before the anchor"
        );
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("count-in 1 bar"),
            "feedback must name the count-in: {feedback}"
        );
        assert!(
            feedback.contains("pre-roll 1 bar"),
            "feedback must name the pre-roll: {feedback}"
        );

        // Session origin at beat 0: a dropped note one beat in
        // (inside the count-in bar) and a kept note one beat after
        // the anchor at beat 8.
        let rate = core.get_sample_rate();
        let beat = core.beats_to_samples(1.0);
        let host_at = |offset: u64| {
            1_000_000_000_u64 + (offset as f64 * 1_000_000_000.0 / rate).round() as u64
        };
        let packets = serde_json::json!([
            {"source_unique_id": 7, "host_time": host_at(0), "data_hex": "b00100"},
            {"source_unique_id": 7, "host_time": host_at(beat), "data_hex": "903c5a"},
            {"source_unique_id": 7, "host_time": host_at(2 * beat), "data_hex": "803c00"},
            {"source_unique_id": 7, "host_time": host_at(9 * beat), "data_hex": "903e46"},
            {"source_unique_id": 7, "host_time": host_at(10 * beat), "data_hex": "803e00"},
        ])
        .to_string();
        assert_eq!(core.append_midi_recording_input_json(&packets), 4);
        app.finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert_only_anchor_note_committed(&core, midi);
        app.set_session_preroll_bars(0);
    }

    #[test]
    fn mixed_preroll_punch_drops_midi_before_punch_in_and_keeps_audio_window() {
        let (mut app, core, track) = punch_recording_app();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.refresh_arrange_state(&core);
        app.set_session_preroll_bars(1);
        let punch_in = core.beats_to_samples(8.0);
        let punch_out = core.beats_to_samples(12.0);
        assert!(core.set_punch_points(Some(punch_in), Some(punch_out), true));
        core.set_playhead(punch_in);

        app.start_transport_recording(&core, 2).unwrap();
        assert!(core.recording_preview_active());
        assert!(core.midi_recording_active());
        assert_eq!(core.get_playhead(), core.beats_to_samples(4.0));

        assert_eq!(
            core.append_midi_recording_input_json(&preroll_midi_packets(&core)),
            4
        );
        let playback_start = core.beats_to_samples(4.0);
        let total_frames = (punch_out - playback_start) as usize + 4096;
        core.append_recording_preview(&vec![0.5f32; total_frames * 2])
            .unwrap();

        let (start_beat, frames) = finish_and_place(&mut app, &core, track);
        assert_eq!(start_beat, 8.0, "audio take must open at punch-in");
        assert_eq!(frames, (punch_out - punch_in) as usize);
        assert_only_anchor_note_committed(&core, midi);
        app.set_session_preroll_bars(0);
    }

    #[test]
    fn live_audition_decision_arbitrates_recording_learn_and_target() {
        // Recording or an open learn panel owns the stream: no drain.
        assert_eq!(live_audition_decision(true, false, Some(7), Some(9)), None);
        assert_eq!(live_audition_decision(false, true, Some(7), Some(9)), None);
        assert_eq!(live_audition_decision(true, true, Some(7), Some(9)), None);
        // Idle: the armed MIDI track wins over the piano selection.
        assert_eq!(
            live_audition_decision(false, false, Some(7), Some(9)),
            Some(7)
        );
        // No armed track: the (kind-checked) piano selection is next.
        assert_eq!(live_audition_decision(false, false, None, Some(9)), Some(9));
        assert_eq!(live_audition_decision(false, false, None, None), None);
    }

    #[test]
    fn live_audition_release_fires_on_switch_and_stop_only() {
        assert_eq!(live_audition_release_on_switch(Some(7), Some(7)), None);
        assert_eq!(live_audition_release_on_switch(Some(7), Some(9)), Some(7));
        assert_eq!(live_audition_release_on_switch(Some(7), None), Some(7));
        assert_eq!(live_audition_release_on_switch(None, Some(9)), None);
        assert_eq!(live_audition_release_on_switch(None, None), None);
        assert!(is_midi_audition_kind("Midi"));
        assert!(is_midi_audition_kind("Instrument"));
        assert!(!is_midi_audition_kind("Audio"));
    }

    #[test]
    fn punch_locator_range_beats_gates_on_enabled_and_both_points() {
        let to_beats = |sample: u64| sample as f64 / 1000.0;
        // Enabled with an ordered pair: segment spans punch-in..out.
        assert_eq!(
            punch_locator_range_beats(true, Some(4000), Some(8000), to_beats),
            Some((4.0, 8.0))
        );
        // Disabled punch never paints, even with both points set.
        assert_eq!(
            punch_locator_range_beats(false, Some(4000), Some(8000), to_beats),
            None
        );
        // Either point missing: no segment.
        assert_eq!(
            punch_locator_range_beats(true, None, Some(8000), to_beats),
            None
        );
        assert_eq!(
            punch_locator_range_beats(true, Some(4000), None, to_beats),
            None
        );
        assert_eq!(punch_locator_range_beats(true, None, None, to_beats), None);
        // Empty or inverted pairs paint nothing.
        assert_eq!(
            punch_locator_range_beats(true, Some(4000), Some(4000), to_beats),
            None
        );
        assert_eq!(
            punch_locator_range_beats(true, Some(8000), Some(4000), to_beats),
            None
        );
        // A conversion that yields non-finite beats paints nothing.
        assert_eq!(
            punch_locator_range_beats(true, Some(4000), Some(8000), |_| f64::NAN),
            None
        );
    }

    #[test]
    fn punch_locator_range_reads_core_and_coexists_with_cycle() {
        let (_app, core, _track) = punch_recording_app();
        // Unset punch: no segment.
        assert_eq!(punch_locator_range(&core), None);

        // Cycle 6..10 beats behind punch 4..8 beats: the overlap must
        // not suppress either range — punch paints from its own
        // getters while the cycle brace keeps its own.
        assert!(core.set_cycle_range(
            core.beats_to_samples(6.0),
            core.beats_to_samples(10.0),
            true
        ));
        assert!(core.set_punch_points(
            Some(core.beats_to_samples(4.0)),
            Some(core.beats_to_samples(8.0)),
            true
        ));
        let (start, end) = punch_locator_range(&core).expect("enabled punch segment");
        assert!((start - 4.0).abs() < 1e-6, "punch-in beat: {start}");
        assert!((end - 8.0).abs() < 1e-6, "punch-out beat: {end}");
        assert!((core.samples_to_beats(core.cycle_start_sample()) - 6.0).abs() < 1e-6);
        assert!((core.samples_to_beats(core.cycle_end_sample()) - 10.0).abs() < 1e-6);

        // Points stay set but punch disabled: today's bare ruler.
        assert!(core.set_punch_points(core.punch_start_sample(), core.punch_end_sample(), false));
        assert_eq!(punch_locator_range(&core), None);
    }
