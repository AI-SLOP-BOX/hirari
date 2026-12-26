
    use super::*;

    fn vlq(mut value: u32) -> Vec<u8> {
        let mut bytes = vec![(value & 0x7f) as u8];
        value >>= 7;
        while value != 0 {
            bytes.push(((value & 0x7f) as u8) | 0x80);
            value >>= 7;
        }
        bytes.reverse();
        bytes
    }

    fn track_chunk(events: &[u8]) -> Vec<u8> {
        let mut chunk = Vec::new();
        chunk.extend_from_slice(b"MTrk");
        chunk.extend_from_slice(&(events.len() as u32).to_be_bytes());
        chunk.extend_from_slice(events);
        chunk
    }

    fn meta(delta: u32, kind: u8, data: &[u8]) -> Vec<u8> {
        let mut out = vlq(delta);
        out.extend_from_slice(&[0xff, kind]);
        out.extend_from_slice(&vlq(data.len() as u32));
        out.extend_from_slice(data);
        out
    }

    fn note_on(delta: u32, pitch: u8, velocity: u8) -> Vec<u8> {
        let mut out = vlq(delta);
        out.extend_from_slice(&[0x90, pitch, velocity]);
        out
    }

    fn note_off(delta: u32, pitch: u8) -> Vec<u8> {
        let mut out = vlq(delta);
        out.extend_from_slice(&[0x80, pitch, 0]);
        out
    }

    fn smf_header(format: u16, tracks: u16, division: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"MThd");
        out.extend_from_slice(&6u32.to_be_bytes());
        out.extend_from_slice(&format.to_be_bytes());
        out.extend_from_slice(&tracks.to_be_bytes());
        out.extend_from_slice(&division.to_be_bytes());
        out
    }

    /// Format-1 SMF: conductor (90 BPM + 3/4 at beat 0) and a "Lead"
    /// track with a lyric and two notes (ticks at PPQ 480).
    fn smf_two_notes() -> Vec<u8> {
        let mut conductor = Vec::new();
        conductor.extend(meta(0, 0x51, &[0x0a, 0x2c, 0x2b])); // 666,667 us = ~90 BPM
        conductor.extend(meta(0, 0x58, &[3, 2, 24, 8])); // 3/4
        conductor.extend(meta(0, 0x2f, &[]));
        let mut lead = Vec::new();
        lead.extend(meta(0, 0x03, b"Lead"));
        lead.extend(meta(0, 0x05, b"la"));
        lead.extend(note_on(0, 60, 100));
        lead.extend(note_off(480, 60));
        lead.extend(note_on(0, 64, 90));
        lead.extend(note_off(240, 64));
        lead.extend(meta(0, 0x2f, &[]));
        let mut out = smf_header(1, 2, 480);
        out.extend(track_chunk(&conductor));
        out.extend(track_chunk(&lead));
        out
    }

    /// Format-1 SMF: 120 BPM conductor with 3/4 at beat 0 and 6/8 at
    /// beat 8 (3840 ticks at PPQ 480), plus one Lead note. The beat-8
    /// signature is what makes a stale-rate replay observable: at 120 BPM
    /// beat 8 is 4 seconds of audio, i.e. 176,400 samples at 44.1 kHz and
    /// 192,000 at 48 kHz.
    fn smf_signatures_at_beat8() -> Vec<u8> {
        let mut conductor = Vec::new();
        conductor.extend(meta(0, 0x51, &[0x07, 0xa1, 0x20])); // 500,000 us = 120 BPM
        conductor.extend(meta(0, 0x58, &[3, 2, 24, 8])); // 3/4 at beat 0
        conductor.extend(meta(3840, 0x58, &[6, 3, 24, 8])); // 6/8 at beat 8
        conductor.extend(meta(0, 0x2f, &[]));
        let mut lead = Vec::new();
        lead.extend(meta(0, 0x03, b"Lead"));
        lead.extend(note_on(0, 60, 100));
        lead.extend(note_off(480, 60));
        lead.extend(meta(0, 0x2f, &[]));
        let mut out = smf_header(1, 2, 480);
        out.extend(track_chunk(&conductor));
        out.extend(track_chunk(&lead));
        out
    }

    fn bend(delta: u32, status_channel: u8, raw: u16) -> Vec<u8> {
        let mut out = vlq(delta);
        out.extend_from_slice(&[
            0xe0 | status_channel,
            (raw & 0x7f) as u8,
            ((raw >> 7) & 0x7f) as u8,
        ]);
        out
    }

    fn cc(delta: u32, number: u8, value: u8) -> Vec<u8> {
        let mut out = vlq(delta);
        out.extend_from_slice(&[0xb0, number, value]);
        out
    }

    /// Format-1 SMF at 120 BPM: conductor plus a "Lead" track carrying
    /// bend/CC1/CC11 around two notes (PPQ 480, so tick 480 = beat 1).
    /// The second CC1 rides running status off the preceding CC11.
    fn smf_with_controllers() -> Vec<u8> {
        let mut conductor = Vec::new();
        conductor.extend(meta(0, 0x51, &[0x07, 0xa1, 0x20])); // 500,000 us = 120 BPM
        conductor.extend(meta(0, 0x2f, &[]));
        let mut lead = Vec::new();
        lead.extend(meta(0, 0x03, b"Lead"));
        lead.extend(bend(0, 0, 8192)); // center, value 0 at beat 0
        lead.extend(cc(0, 1, 42)); // CC1 = 42 at beat 0
        lead.extend(note_on(0, 60, 100));
        lead.extend(note_off(480, 60));
        lead.extend(cc(0, 11, 99)); // CC11 = 99 at beat 1
        // Running status: reuses the 0xb0 above, so this is CC1 = 43.
        lead.extend(vlq(240));
        lead.extend_from_slice(&[1, 43]); // at beat 1.5
        lead.extend(bend(0, 0, 12288)); // value 4096 at beat 1.5
        lead.extend(note_on(0, 64, 90));
        lead.extend(note_off(480, 64));
        lead.extend(meta(0, 0x2f, &[]));
        let mut out = smf_header(1, 2, 480);
        out.extend(track_chunk(&conductor));
        out.extend(track_chunk(&lead));
        out
    }

    fn imported_track_id(core: &HirariCore, name: &str) -> u32 {
        layout_tracks(core)
            .as_array()
            .expect("layout tracks")
            .iter()
            .find(|track| track.get("name").and_then(serde_json::Value::as_str) == Some(name))
            .unwrap_or_else(|| panic!("imported track {name} must exist"))
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .expect("track id") as u32
    }

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "hirari-import-test-{}-{name}",
            std::process::id()
        ))
    }

    fn layout_tracks(core: &HirariCore) -> serde_json::Value {
        serde_json::from_str(&core.get_project_layout_json()).expect("layout must parse")
    }

    #[test]
    fn midi_import_creates_track_notes_and_maps_in_one_undo() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let path = temp_path("two-notes.mid");
        std::fs::write(&path, smf_two_notes()).expect("fixture must write");
        let undo_before = core.undo_depth();

        let report = core
            .import_midi_file(path.to_str().unwrap())
            .expect("MIDI import must succeed");
        assert_eq!(report.tracks, 1, "only the Lead track carries notes");
        assert_eq!(report.notes, 2);
        assert_eq!(report.tempo_events, 1);
        assert_eq!(report.time_signature_events, 1);
        assert_eq!(report.controllers_written, 0, "fixture carries no controllers");
        assert_eq!(report.controllers_dropped_out_of_range, 0);
        assert_eq!(report.controllers_dropped_lane_cap, 0);

        let layout = layout_tracks(&core);
        let tracks = layout.as_array().expect("layout tracks");
        let lead = tracks
            .iter()
            .find(|track| track.get("name").and_then(serde_json::Value::as_str) == Some("Lead"))
            .expect("imported track must keep the parser name");
        assert_eq!(
            lead.get("type").and_then(serde_json::Value::as_str),
            Some("Midi")
        );

        let notes: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let notes = notes.as_array().expect("notes array");
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0]["pitch"], 60);
        assert_eq!(notes[0]["lyric"], "la");
        assert_eq!(notes[1]["pitch"], 64);
        let first_start = notes[0]["start_sample"].as_u64().unwrap();
        assert_eq!(first_start, 0);
        let second_start = notes[1]["start_sample"].as_u64().unwrap();
        let second_beat = core.samples_to_beats(second_start);
        assert!((second_beat - 1.0).abs() < 1.0e-3, "second note at beat 1: {second_beat}");

        let packed_tempo = core.tempo_read_events();
        assert_eq!(packed_tempo.len() % 3, 0);
        let bpm = packed_tempo[1];
        assert!((bpm - 90.0).abs() < 0.01, "tempo map applied: {bpm}");
        let packed_sig = core.tempo_read_signatures();
        assert_eq!(packed_sig.len(), 3);
        assert_eq!(packed_sig[1], 3.0);
        assert_eq!(packed_sig[2], 4.0);

        assert_eq!(
            core.undo_depth(),
            undo_before + 1,
            "the whole import is one undo entry"
        );
        core.undo();
        assert_eq!(core.undo_depth(), undo_before);
        let notes_after_undo: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON after undo");
        assert!(
            notes_after_undo.as_array().is_some_and(|notes| notes.is_empty()),
            "one undo removes the imported notes: {notes_after_undo}"
        );
        let layout_after = layout_tracks(&core);
        assert!(
            layout_after
                .as_array()
                .is_none_or(|tracks| tracks
                    .iter()
                    .all(|track| track.get("name").and_then(serde_json::Value::as_str)
                        != Some("Lead"))),
            "one undo removes the imported track"
        );
        let bpm_after_undo = core.tempo_read_events()[1];
        assert!(
            (bpm_after_undo - 120.0).abs() < 0.5,
            "one undo restores the prior tempo, got {bpm_after_undo}"
        );
        let sig_after_undo = core.tempo_read_signatures();
        assert!(
            sig_after_undo.is_empty()
                || (sig_after_undo.len() == 3 && sig_after_undo[1] == 4.0 && sig_after_undo[2] == 4.0),
            "one undo restores the prior signature (default 4/4 or none): {sig_after_undo:?}"
        );

        core.redo();
        let notes_after_redo: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON after redo");
        assert_eq!(notes_after_redo.as_array().map(Vec::len), Some(2));

        let _ = std::fs::remove_file(&path);
    }

    /// Round-23 audit P2#5 regression: the import's signature replay passed
    /// the sample rate captured at import time to the FFI mutator. After a
    /// sample-rate switch rescaled the map to 48 kHz, Undo/Redo therefore
    /// recomputed signature anchors at 44.1 kHz against tempo events in
    /// 48 kHz units AND stored the stale 44.1 kHz as the map's recorded
    /// rate, so a later rescale back no-oped at the wrong positions.
    /// Replay must resolve beats at the map's current recorded rate, like
    /// the tempo-module replay closures. The prior map carries a 5/4 at
    /// beat 4 (2 s at the default 120 BPM) so the Undo leg is observable
    /// too, not just Redo: 88,200 @ 44.1 kHz vs 96,000 @ 48 kHz.
    #[test]
    fn midi_import_signature_replay_uses_rescaled_rate_after_rate_switch() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let tempo = core.tempo_state as *mut std::ffi::c_void;
        let recorded_rate = || crate::tempo::recorded_sample_rate(tempo);
        let signature = |beat: f64| signature_at(tempo, beat);

        // Prior signature map authored at the offline engine's 44.1 kHz.
        unsafe {
            crate::tempo::hirari_tempo_map_clear_time_signatures(tempo);
            assert!(crate::tempo::hirari_tempo_map_add_time_signature(
                tempo, 0.0, 4, 4, 44_100.0
            ));
            assert!(crate::tempo::hirari_tempo_map_add_time_signature(
                tempo, 4.0, 5, 4, 44_100.0
            ));
        }
        let prior = signature(4.0).expect("prior 5/4 at beat 4");
        assert_eq!(
            (prior.numerator, prior.denominator, prior.sample_pos),
            (5, 4, 88_200)
        );
        assert_eq!(recorded_rate(), Some(44_100.0));

        let path = temp_path("signatures-beat8.mid");
        std::fs::write(&path, smf_signatures_at_beat8()).expect("fixture must write");
        let report = core
            .import_midi_file(path.to_str().unwrap())
            .expect("MIDI import must succeed");
        assert_eq!(report.time_signature_events, 2);
        let imported = signature(8.0).expect("imported 6/8 at beat 8");
        assert_eq!(
            (imported.numerator, imported.denominator, imported.sample_pos),
            (6, 8, 176_400)
        );
        assert_eq!(recorded_rate(), Some(44_100.0));

        // Same-rate leg: without a rate switch, replay is the identity.
        core.undo();
        let prior = signature(4.0).expect("prior 5/4 restored at beat 4");
        assert_eq!(
            (prior.numerator, prior.denominator, prior.sample_pos),
            (5, 4, 88_200),
            "same-rate undo restores the prior signature verbatim"
        );
        assert_eq!(recorded_rate(), Some(44_100.0));
        core.redo();
        let imported = signature(8.0).expect("imported 6/8 replayed at beat 8");
        assert_eq!(
            (imported.numerator, imported.denominator, imported.sample_pos),
            (6, 8, 176_400),
            "same-rate redo restores the imported signature verbatim"
        );
        assert_eq!(recorded_rate(), Some(44_100.0));

        // Rate switch: rescale the map to 48 kHz exactly as
        // `prepare_to_play` does on a device swap. The undo closures'
        // captured handle rate stays 44.1 kHz; the map authority is 48 kHz.
        assert!(unsafe { crate::tempo::hirari_tempo_map_rescale_for_sample_rate(tempo, 48_000.0) });
        let imported = signature(8.0).expect("imported 6/8 after rescale");
        assert_eq!(imported.sample_pos, 192_000);
        assert_eq!(recorded_rate(), Some(48_000.0));

        // Undo after the switch: the prior 5/4 must land beat-exact at its
        // 48 kHz position (96,000), not recomputed at the captured
        // 44.1 kHz (88,200), and the recorded rate must stay 48 kHz
        // instead of being re-poisoned by the replay mutator call.
        core.undo();
        let prior = signature(4.0).expect("prior 5/4 restored at beat 4 after switch");
        assert_eq!(
            (prior.numerator, prior.denominator, prior.sample_pos),
            (5, 4, 96_000),
            "undo replay must convert at the rescaled 48 kHz rate"
        );
        assert_eq!(recorded_rate(), Some(48_000.0));

        core.redo();
        let imported = signature(8.0).expect("imported 6/8 replayed at beat 8 after switch");
        assert_eq!(
            (imported.numerator, imported.denominator, imported.sample_pos),
            (6, 8, 192_000),
            "redo replay must convert at the rescaled 48 kHz rate"
        );
        assert_eq!(recorded_rate(), Some(48_000.0));

        // No poisoning: rescaling back to 44.1 kHz actually rescales. With
        // a poisoned recorded rate of 44.1 kHz this call would no-op and
        // leave the beat-8 anchor stranded at 192,000.
        assert!(unsafe { crate::tempo::hirari_tempo_map_rescale_for_sample_rate(tempo, 44_100.0) });
        let imported = signature(8.0).expect("imported 6/8 after round-trip rescale");
        assert_eq!(imported.sample_pos, 176_400);
        assert_eq!(recorded_rate(), Some(44_100.0));

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn midi_import_refuses_empty_file_and_parse_failures_without_tracks() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let tracks_before = layout_tracks(&core)
            .as_array()
            .map(Vec::len)
            .unwrap_or_default();
        let undo_before = core.undo_depth();

        // Conductor-only SMF: tempo but no notes anywhere.
        let mut conductor = Vec::new();
        conductor.extend(meta(0, 0x51, &[0x07, 0xa1, 0x20])); // 500,000 us = 120 BPM
        conductor.extend(meta(0, 0x2f, &[]));
        let mut bytes = smf_header(0, 1, 480);
        bytes.extend(track_chunk(&conductor));
        let empty_path = temp_path("empty.mid");
        std::fs::write(&empty_path, &bytes).expect("fixture must write");
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.import_midi_file_diagnostic_json(empty_path.to_str().unwrap()),
        )
        .expect("diagnostic must parse");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "empty_import");

        let garbage_path = temp_path("garbage.mid");
        std::fs::write(&garbage_path, b"not midi at all").expect("fixture must write");
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.import_midi_file_diagnostic_json(garbage_path.to_str().unwrap()),
        )
        .expect("diagnostic must parse");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "midi_parse_failed");

        let tracks_after = layout_tracks(&core)
            .as_array()
            .map(Vec::len)
            .unwrap_or_default();
        assert_eq!(tracks_after, tracks_before, "refusals create no tracks");
        assert_eq!(core.undo_depth(), undo_before, "refusals record no undo");

        let _ = std::fs::remove_file(&empty_path);
        let _ = std::fs::remove_file(&garbage_path);
    }

    #[test]
    fn midi_import_refuses_inside_an_open_undo_transaction() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let path = temp_path("nested.mid");
        std::fs::write(&path, smf_two_notes()).expect("fixture must write");

        core.begin_undo_transaction("Edit MIDI Notes");
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.import_midi_file_diagnostic_json(path.to_str().unwrap()),
        )
        .expect("diagnostic must parse");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "undo_transaction_active");
        assert!(core.abort_undo_transaction());

        // The refusal did not consume the transaction machinery: the
        // same import succeeds once the outer transaction is gone.
        assert!(core.import_midi_file(path.to_str().unwrap()).is_ok());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn musicxml_import_creates_notes_and_tempo_from_inline_xml() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<direction><direction-type><words>Tempo</words></direction-type><sound tempo="140"/></direction>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><lyric><text>hi</text></lyric></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>2</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let path = temp_path("score.musicxml");
        std::fs::write(&path, xml).expect("fixture must write");

        let report = core
            .import_musicxml_file(path.to_str().unwrap())
            .expect("MusicXML import must succeed");
        assert_eq!(report.tracks, 1);
        assert_eq!(report.notes, 2);
        assert_eq!(report.tempo_events, 1);
        assert_eq!(report.time_signature_events, 1);

        let layout = layout_tracks(&core);
        assert!(
            layout
                .as_array()
                .is_some_and(|tracks| tracks.iter().any(|track| track
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    == Some("Piano"))),
            "part name becomes the track name"
        );
        let notes: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let notes = notes.as_array().expect("notes array");
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0]["pitch"], 60);
        assert_eq!(notes[0]["lyric"], "hi");
        assert_eq!(notes[1]["pitch"], 64);
        let second_beat = core.samples_to_beats(notes[1]["start_sample"].as_u64().unwrap());
        assert!((second_beat - 1.0).abs() < 1.0e-3, "second note at beat 1: {second_beat}");

        let bpm = core.tempo_read_events()[1];
        assert!((bpm - 140.0).abs() < 0.01, "score tempo applied: {bpm}");

        core.undo();
        let notes_after: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON after undo");
        assert!(
            notes_after.as_array().is_some_and(|notes| notes.is_empty()),
            "one undo removes the MusicXML import"
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn musicxml_import_restores_repeat_range_as_cycle() {
        // Batch 571: <repeat> barlines restore the cycle range
        // after a successful import (engine transport state).
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="2"><barline location="left"><repeat direction="forward"/></barline>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="3">
<note><pitch><step>E</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<barline location="right"><repeat direction="backward"/></barline>
</measure>
</part></score-partwise>"#;
        let path = temp_path("score_repeat.musicxml");
        std::fs::write(&path, xml).expect("fixture must write");
        let report = core
            .import_musicxml_file(path.to_str().unwrap())
            .expect("MusicXML import must succeed");
        assert_eq!(report.notes, 3);
        assert_eq!(
            core.cycle_start_sample(),
            core.beats_to_samples(4.0),
            "forward repeat at beat 4 becomes the cycle start"
        );
        assert_eq!(
            core.cycle_end_sample(),
            core.beats_to_samples(12.0),
            "backward repeat at beat 12 becomes the cycle end"
        );
        assert!(core.is_loop_enabled(), "cycle is enabled after import");
        // Batch 572: the imported repeat is also authored.
        let sections: Vec<serde_json::Value> =
            serde_json::from_str(&core.repeat_sections_json()).unwrap();
        assert_eq!(sections.len(), 1, "imported repeat becomes a section: {sections:?}");
        assert_eq!(sections[0]["start_beat"].as_f64(), Some(4.0));
        assert_eq!(sections[0]["end_beat"].as_f64(), Some(12.0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn musicxml_import_collects_all_repeat_pairs_as_sections() {
        // Batch 589: every complete repeat pair lands as an
        // authored section; the cycle follows the first pair.
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<barline location="left"><repeat direction="forward"/></barline>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="2">
<note><pitch><step>D</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<barline location="right"><repeat direction="backward"/></barline>
</measure>
<measure number="3"><barline location="left"><repeat direction="forward"/></barline>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="4">
<note><pitch><step>F</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<barline location="right"><repeat direction="backward"/></barline>
</measure>
</part></score-partwise>"#;
        let path = temp_path("score_repeats.musicxml");
        std::fs::write(&path, xml).expect("fixture must write");
        let report = core
            .import_musicxml_file(path.to_str().unwrap())
            .expect("MusicXML import must succeed");
        assert_eq!(report.notes, 4);
        assert_eq!(core.cycle_start_sample(), core.beats_to_samples(0.0));
        assert_eq!(core.cycle_end_sample(), core.beats_to_samples(8.0));
        let sections: Vec<serde_json::Value> =
            serde_json::from_str(&core.repeat_sections_json()).unwrap();
        assert_eq!(sections.len(), 2, "both pairs authored: {sections:?}");
        assert_eq!(sections[0]["start_beat"].as_f64(), Some(0.0));
        assert_eq!(sections[0]["end_beat"].as_f64(), Some(8.0));
        assert_eq!(sections[1]["start_beat"].as_f64(), Some(8.0));
        assert_eq!(sections[1]["end_beat"].as_f64(), Some(16.0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn musicxml_export_emits_cycle_as_repeat_barlines() {
        // Batch 571: exporting with an enabled cycle writes
        // <repeat> barlines that parse back to the same range.
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        for beat in 0..16 {
            let start = core.beats_to_samples(f64::from(beat));
            core.set_midi_note(
                track,
                60,
                90,
                start,
                core.beats_to_samples(f64::from(beat) + 1.0) - start,
            );
        }
        assert!(core.set_cycle_range(
            core.beats_to_samples(4.0),
            core.beats_to_samples(12.0),
            true,
        ));
        let path = temp_path("score_export_repeat.musicxml");
        let count = core
            .export_musicxml(path.to_str().unwrap())
            .expect("MusicXML export must succeed");
        assert_eq!(count, 16);
        let score = crate::musicxml::read_musicxml(&path).expect("export re-reads");
        let (start, end) = score.repeat_range.expect("repeat range exported");
        assert!((start - 4.0).abs() < 1.0e-3, "repeat start {start}");
        assert!((end - 12.0).abs() < 1.0e-3, "repeat end {end}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn musicxml_export_uses_first_authored_repeat_without_cycle_and_cycle_wins() {
        // Batch 581/590: with no cycle enabled the authored
        // sections are the written MusicXML ranges; an enabled
        // cycle leads them (exact duplicates dropped).
        let _guard = crate::tests::native_engine_test_guard();
        let build = |with_cycle: bool| {
            let core = HirariCore::new_offline().expect("offline core must initialize");
            let track = core.add_midi_track();
            assert_ne!(track, 0);
            for beat in 0..16 {
                let start = core.beats_to_samples(f64::from(beat));
                core.set_midi_note(
                    track,
                    60,
                    90,
                    start,
                    core.beats_to_samples(f64::from(beat) + 1.0) - start,
                );
            }
            assert!(core.upsert_repeat_section(1, 4.0, 12.0));
            if with_cycle {
                assert!(core.set_cycle_range(
                    core.beats_to_samples(0.0),
                    core.beats_to_samples(4.0),
                    true,
                ));
            }
            let path = temp_path("score_export_repeat_authored.musicxml");
            core.export_musicxml(path.to_str().unwrap())
                .expect("MusicXML export must succeed");
            let score = crate::musicxml::read_musicxml(&path).expect("export re-reads");
            let _ = std::fs::remove_file(&path);
            (
                score.repeat_range.expect("a repeat range must be exported"),
                score.repeat_ranges,
            )
        };
        let ((start, end), ranges) = build(false);
        assert!((start - 4.0).abs() < 1.0e-3, "authored start {start}");
        assert!((end - 12.0).abs() < 1.0e-3, "authored end {end}");
        assert_eq!(ranges, vec![(4.0, 12.0)]);
        let ((start, end), ranges) = build(true);
        assert!((start - 0.0).abs() < 1.0e-3, "cycle leads: {start}");
        assert!((end - 4.0).abs() < 1.0e-3, "cycle end leads: {end}");
        // Batch 590: the authored section is written too, after
        // the cycle, instead of being shadowed by it.
        assert_eq!(ranges, vec![(0.0, 4.0), (4.0, 12.0)]);
    }

    #[test]
    fn musicxml_import_merges_harmony_chord_symbols() {
        // Batch 505: <harmony> symbols land on the chord lane in
        // one merge; the native undo removes the imported notes
        // (chord history is its own stack — declared).
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<harmony><root><root-step>C</root-step></root><kind>major</kind></harmony>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="2">
<harmony><root><root-step>G</root-step></root><kind>dominant</kind></harmony>
<note><pitch><step>G</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let path = temp_path("score_harmony.musicxml");
        std::fs::write(&path, xml).expect("fixture must write");
        let report = core
            .import_musicxml_file(path.to_str().unwrap())
            .expect("harmony import must succeed");
        assert_eq!(report.notes, 2);
        let chords: serde_json::Value =
            serde_json::from_str(&core.chord_track_json()).expect("chord JSON");
        let chords = chords.as_array().expect("chord array");
        assert_eq!(chords.len(), 2, "chords: {chords:?}");
        assert_eq!(chords[0]["name"], "C");
        assert_eq!(chords[0]["tick"], 0);
        assert_eq!(chords[1]["name"], "G7");
        assert_eq!(chords[1]["tick"], 3840);
        assert_eq!(chords[1]["intervals"], serde_json::json!([0, 4, 7, 10]));
        let _ = std::fs::remove_file(&path);
    }
