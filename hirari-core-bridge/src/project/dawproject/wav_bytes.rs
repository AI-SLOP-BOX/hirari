
    use super::*;
    use crate::project_contracts::{MarkerContract, MidiNoteContract, WarpMarkerContract};

    fn wav_bytes(frames: u32) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(44 + frames as usize * 2);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&48_000u32.to_le_bytes());
        bytes.extend_from_slice(&96_000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(frames * 2).to_le_bytes());
        bytes.resize(44 + frames as usize * 2, 0);
        bytes
    }

    fn note(track_id: u32, pitch: u8, start_sample: u64) -> MidiNoteContract {
        MidiNoteContract {
            track_id,
            region_id: 0,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 100,
            start_sample,
            length_samples: 4_800,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 5_000,
            portamento_samples: 0,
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
        
            muted: false,}
    }

    // The interchange promise: what export writes, import must read back
    // with tracks, clips, warps, notes and markers intact. This is the
    // first end-to-end DAWproject round trip in the tree.
    #[test]
    fn export_import_round_trip_preserves_arrangement() {
        let root = std::env::temp_dir().join(format!(
            "hirari-dawproject-roundtrip-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("tone.wav"), wav_bytes(4_800)).unwrap();
        let layout = r#"[{"id":7,"name":"Vocal","type":"Audio","regions":[]},{"id":9,"name":"Keys","type":"Midi","regions":[]}]"#;
        let mut document =
            ProjectDocument::from_layout_json("Roundtrip", 120.0, 48_000.0, layout).unwrap();
        document.regions.push(ProjectRegion {
            // Non-sequential id: must survive the round trip.
            id: 41,
            track_id: 7,
            name: "Vox".to_string(),
            path: "tone.wav".to_string(),
            start: 0,
            length: 4_800,
            source_length: 4_800,
            source_sample_rate: 48_000,
            source_offset: 0,
            base_source_offset: 0,
            base_length: 4_800,
            base_start: Some(0),
            muted: false,
            // A locked clip must survive the DAWproject round trip.
            locked: true,
            clip_gain: 0.5,
            // Batch 610: non-default fade shapes (+ lengths)
            // must survive the DAWproject round trip.
            fade_in_samples: 1_200,
            fade_out_samples: 2_400,
            fade_in_shape: 3,
            fade_out_shape: 1,
            // A non-default warp ratio must survive the
            // round trip even though this clip's timeline
            // length, source span, and warp anchors all
            // have slope 1 (no rate/length derivation can
            // recover the ratio; the plain region below
            // stays unwarped and attribute-free).
            warp_ratio: 1.25,
            pitch_preserve_warp: true,
            pitch_semitones: 0.0,
            // A reversed, repeated clip must survive the
            // DAWproject round trip (the plain region below
            // stays forward / single-pass and attribute-free).
            reverse: true,
            loop_count: 3,
            sync_group: 0,
            processing_history: Vec::new(),
            range_edits: Vec::new(),
            audio_note_segments: Vec::new(),
        });
        // A plain forward, single-pass region on the second
        // track: it must export without the custom clip
        // attributes and import back with the defaults.
        document.regions.push(ProjectRegion {
            // Non-sequential id: must survive the round trip.
            id: 97,
            track_id: 9,
            name: "Plain".to_string(),
            path: "tone.wav".to_string(),
            start: 9_600,
            length: 4_800,
            source_length: 4_800,
            source_sample_rate: 48_000,
            source_offset: 0,
            base_source_offset: 0,
            base_length: 4_800,
            base_start: Some(9_600),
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
        });
        document.warp_markers = vec![
            WarpMarkerContract {
                marker_id: "w0".to_string(),
                region_id: 41,
                source_sample: 0,
                timeline_sample: 0,
                algorithm: "linear-anchor-map".to_string(),
                pitch_semitones: 0.0,
                transient: false,
                analysis_generation: 0,
                cache_generation: 0,
            },
            WarpMarkerContract {
                marker_id: "w1".to_string(),
                region_id: 41,
                source_sample: 2_400,
                timeline_sample: 2_400,
                algorithm: "linear-anchor-map".to_string(),
                pitch_semitones: 0.0,
                transient: false,
                analysis_generation: 0,
                cache_generation: 0,
            },
        ];
        document.midi_notes = vec![note(9, 64, 4_800), note(9, 60, 0)];
        // Batch 462: notation authorship rides the DAWproject note
        // (voice 3 + grace on the later note; the plain note must
        // stay attribute-free for byte stability).
        document.midi_notes[0].voice = 2;
        document.midi_notes[0].grace = true;
        // Batch 506: the remaining authored marks ride along too
        // (end roles on the plain note).
        document.midi_notes[0].fermata = true;
        document.midi_notes[0].breath = true;
        document.midi_notes[0].slur_start = true;
        document.midi_notes[0].hairpin = 1;
        document.midi_notes[0].ottava = 1;
        document.midi_notes[1].slur_end = true;
        document.midi_notes[1].hairpin = 2;
        document.midi_notes[1].ottava = 4;
        // Batch 513: ornament marks ride along too.
        document.midi_notes[0].ornament = 2;
        document.midi_notes[1].ornament = 5;
        // Batch 515: arpeggio mark on the authored note only.
        document.midi_notes[0].arpeggio = true;
        // Batch 516: tremolo slashes on the authored note only.
        document.midi_notes[0].tremolo = 2;
        // Batch 517: glissando span across the pair.
        document.midi_notes[0].gliss_start = true;
        document.midi_notes[1].gliss_end = true;
        // Batch 518: cue mark on the authored note only.
        document.midi_notes[0].cue = true;
        // Batch 519: harmonic diamond on the authored note only.
        document.midi_notes[0].harmonic = true;
        // Batch 522: fingering digit on the authored note only.
        document.midi_notes[0].fingering = 3;
        // Batch 526: let-ring mark on the authored note only.
        document.midi_notes[0].let_ring = true;
        // Batch 531: slash head on the authored note only.
        document.midi_notes[0].slash_head = true;
        // Batch 532: string number on the authored note only.
        document.midi_notes[0].string_number = 4;
        // Batch 533: parenthesized mark on the authored note only.
        document.midi_notes[0].parenthesized = true;
        // Batch 566: volta ending role on the authored note only.
        document.midi_notes[0].volta = 1;
        document.midi_notes[1].volta = 2;
        // Batch 584: the enabled transport cycle rides along
        // too (beats 4..12 at the fixture's 120 bpm / 48 kHz).
        document.cycle_start_sample = 96_000;
        document.cycle_end_sample = 288_000;
        document.cycle_enabled = true;
        // Batch 580: authored repeat sections ride along too.
        document.repeat_sections = vec![
            crate::project_contracts::RepeatSectionContract {
                id: 3,
                start_beat: 4.0,
                end_beat: 12.0,
            },
            crate::project_contracts::RepeatSectionContract {
                id: 7,
                start_beat: 16.0,
                end_beat: 32.0,
            },
        ];
        // Arrangement markers: the authored one carries a color, a
        // range end, and a non-sequential id (all must round-trip);
        // the plain one stays attribute-free on export.
        document.markers = vec![
            MarkerContract {
                id: 4,
                label: "Intro".to_string(),
                beat: 0.0,
                color: "#ff8800".to_string(),
                end_beat: Some(4.0),
            },
            MarkerContract {
                id: 9,
                label: "Verse".to_string(),
                beat: 8.0,
                color: String::new(),
                end_beat: None,
            },
        ];
        document.validate().unwrap();

        let archive = root.join("roundtrip.dawproject");
        let report = export_dawproject_file(&document, &root.join("song.hirari"), &archive)
            .expect("export must succeed");
        assert_eq!(report.audio_clip_count, 2);
        assert_eq!(report.embedded_media_count, 2);

        // The authored marker rides as custom color/endBeat
        // attributes; the plain marker keeps the historical
        // attribute-free byte shape.
        let mut exported_project_xml = String::new();
        ZipArchive::new(File::open(&archive).unwrap())
            .unwrap()
            .by_name("project.xml")
            .unwrap()
            .read_to_string(&mut exported_project_xml)
            .unwrap();
        assert!(
            exported_project_xml.contains(
                "<Marker id=\"marker-4\" time=\"0.000000000\" name=\"Intro\" \
                 color=\"#ff8800\" endBeat=\"4.000000000\"/>"
            ),
            "authored marker attributes must export: {exported_project_xml}"
        );
        assert!(
            exported_project_xml
                .contains("<Marker id=\"marker-9\" time=\"8.000000000\" name=\"Verse\"/>"),
            "plain marker must stay attribute-free: {exported_project_xml}"
        );
        // The reversed, repeated clip rides as custom
        // reverse/loopCount attributes right after its lock
        // attribute; the plain clip omits both, so exactly one
        // occurrence of each may appear in the whole document.
        assert!(
            exported_project_xml.contains("locked=\"true\" reverse=\"true\" loopCount=\"3\""),
            "reversed/looped clip attributes must export: {exported_project_xml}"
        );
        assert_eq!(
            exported_project_xml.matches("reverse=").count(),
            1,
            "only the authored clip may carry reverse: {exported_project_xml}"
        );
        assert_eq!(
            exported_project_xml.matches("loopCount=").count(),
            1,
            "only the authored clip may carry loopCount: {exported_project_xml}"
        );
        // The authored clip's source span (4800) cannot be
        // re-derived from its last warp anchor (2400), so it
        // rides as a custom sourceLength in seconds; the plain
        // clip's span is exactly its timeline-derived length and
        // it stays attribute-free.
        assert!(
            exported_project_xml.contains("loopCount=\"3\" sourceLength=\"0.100000000\""),
            "non-derivable sourceLength must export: {exported_project_xml}"
        );
        assert_eq!(
            exported_project_xml.matches("sourceLength=").count(),
            1,
            "only the authored clip may carry sourceLength: {exported_project_xml}"
        );
        // The authored clip's non-default warp ratio rides
        // as a custom warpRatio attribute right after its
        // sourceLength; the plain clip (ratio 1.0) omits it,
        // so exactly one occurrence may appear in the whole
        // document.
        assert!(
            exported_project_xml.contains("sourceLength=\"0.100000000\" warpRatio=\"1.250000000\""),
            "non-default warpRatio must export: {exported_project_xml}"
        );
        assert_eq!(
            exported_project_xml.matches("warpRatio=").count(),
            1,
            "only the authored clip may carry warpRatio: {exported_project_xml}"
        );
        // The standard Clip id carries each region id verbatim
        // (non-sequential here), so the ids survive re-import.
        assert!(
            exported_project_xml.contains("<Clip id=\"clip-41\" name=\"Vox\""),
            "authored clip id must export: {exported_project_xml}"
        );
        assert!(
            exported_project_xml.contains("<Clip id=\"clip-97\" name=\"Plain\""),
            "plain clip id must export: {exported_project_xml}"
        );
        assert_eq!(
            exported_project_xml.matches("<Clip id=\"clip-").count(),
            2,
            "only the two audio clips may carry a clip id: {exported_project_xml}"
        );

        let destination = root.join("imported.hirari");
        let report = import_dawproject_file(&archive, &destination, 48_000.0)
            .expect("the exported archive must import");
        assert_eq!(report.track_count, 2);
        assert_eq!(report.audio_clip_count, 2);

        let loaded = ProjectDocument::load(destination.to_str().unwrap()).unwrap();
        let track_names: Vec<&str> = loaded
            .tracks
            .iter()
            .map(|track| track.name.as_str())
            .collect();
        assert_eq!(track_names, vec!["Vocal", "Keys"]);
        assert_eq!(loaded.regions.len(), 2);
        let region = &loaded.regions[0];
        assert_eq!(region.id, 41, "non-sequential clip id must round-trip: {region:?}");
        assert_eq!(region.track_id, loaded.tracks[0].id);
        assert_eq!(region.start, 0);
        assert_eq!(region.length, 4_800);
        assert!((region.clip_gain - 0.5).abs() < 1e-6);
        assert_eq!(region.fade_in_samples, 1_200);
        assert_eq!(region.fade_out_samples, 2_400);
        assert_eq!(region.fade_in_shape, 3, "fade-in shape must round-trip: {region:?}");
        assert_eq!(region.fade_out_shape, 1, "fade-out shape must round-trip: {region:?}");
        assert!(region.locked, "clip lock must round-trip: {region:?}");
        assert!(region.reverse, "clip reverse must round-trip: {region:?}");
        assert_eq!(region.loop_count, 3, "clip loop count must round-trip: {region:?}");
        assert_eq!(
            region.length, 4_800,
            "loop repeats must not fold into the single-pass length: {region:?}"
        );
        assert_eq!(
            region.source_length, 4_800,
            "source length beyond the last warp anchor must round-trip: {region:?}"
        );
        assert!(
            (region.warp_ratio - 1.25).abs() < 1e-9,
            "non-default warp ratio must round-trip: {region:?}"
        );
        let plain_region = loaded
            .regions
            .iter()
            .find(|candidate| candidate.name == "Plain")
            .expect("plain region survives the round trip");
        assert_eq!(
            plain_region.id, 97,
            "non-sequential plain clip id must round-trip: {plain_region:?}"
        );
        assert!(
            !plain_region.reverse
                && plain_region.loop_count == 1
                && (plain_region.warp_ratio - 1.0).abs() < 1e-9,
            "plain region must import with the forward/single-pass/unwarped defaults: {plain_region:?}"
        );
        assert_eq!(
            plain_region.source_length, 4_800,
            "plain source length must round-trip through the timeline derivation: {plain_region:?}"
        );
        assert_eq!(loaded.warp_markers.len(), 2);
        assert!(loaded
            .warp_markers
            .iter()
            .all(|marker| marker.region_id == region.id));
        let pitches: Vec<u8> = loaded.midi_notes.iter().map(|note| note.pitch).collect();
        assert_eq!(pitches, vec![60, 64]);
        let authored = loaded
            .midi_notes
            .iter()
            .find(|note| note.pitch == 64)
            .expect("authored note survives the round trip");
        assert_eq!(authored.voice, 2, "voice 3 must round-trip: {authored:?}");
        assert!(authored.grace, "grace must round-trip: {authored:?}");
        assert!(authored.fermata, "fermata must round-trip: {authored:?}");
        assert!(authored.breath, "breath must round-trip: {authored:?}");
        assert!(authored.slur_start && !authored.slur_end);
        assert_eq!(authored.hairpin, 1);
        assert_eq!(authored.ottava, 1);
        assert_eq!(authored.ornament, 2, "ornament must round-trip: {authored:?}");
        assert!(authored.arpeggio, "arpeggio must round-trip: {authored:?}");
        assert_eq!(authored.tremolo, 2, "tremolo must round-trip: {authored:?}");
        assert!(authored.gliss_start && !authored.gliss_end);
        assert!(authored.cue, "cue must round-trip: {authored:?}");
        assert!(authored.harmonic, "harmonic must round-trip: {authored:?}");
        assert_eq!(authored.fingering, 3, "fingering must round-trip: {authored:?}");
        assert!(authored.let_ring, "let-ring must round-trip: {authored:?}");
        assert!(authored.slash_head, "slash head must round-trip: {authored:?}");
        assert_eq!(authored.string_number, 4, "string number must round-trip: {authored:?}");
        assert!(authored.parenthesized, "parenthesized must round-trip: {authored:?}");
        assert_eq!(authored.volta, 1, "volta must round-trip: {authored:?}");
        let plain = loaded
            .midi_notes
            .iter()
            .find(|note| note.pitch == 60)
            .expect("plain note survives the round trip");
        assert_eq!(plain.voice, 0);
        assert!(!plain.grace);
        assert!(!plain.fermata && !plain.breath);
        assert!(plain.slur_end && !plain.slur_start);
        assert_eq!(plain.hairpin, 2);
        assert_eq!(plain.ottava, 4);
        assert_eq!(plain.ornament, 5, "ornament must round-trip: {plain:?}");
        assert!(!plain.arpeggio, "plain note stays arpeggio-free: {plain:?}");
        assert_eq!(plain.tremolo, 0, "plain note stays tremolo-free: {plain:?}");
        assert!(plain.gliss_end && !plain.gliss_start);
        assert!(!plain.cue, "plain note stays cue-free: {plain:?}");
        assert!(!plain.harmonic, "plain note stays harmonic-free: {plain:?}");
        assert_eq!(plain.fingering, 0, "plain note stays fingering-free: {plain:?}");
        assert!(!plain.let_ring, "plain note stays let-ring-free: {plain:?}");
        assert!(!plain.slash_head, "plain note stays slash-free: {plain:?}");
        assert_eq!(plain.string_number, 0, "plain note stays string-free: {plain:?}");
        assert!(!plain.parenthesized, "plain note stays paren-free: {plain:?}");
        assert_eq!(plain.volta, 2, "second ending must round-trip: {plain:?}");
        assert_eq!(
            loaded.markers,
            vec![
                MarkerContract {
                    id: 4,
                    label: "Intro".to_string(),
                    beat: 0.0,
                    color: "#ff8800".to_string(),
                    end_beat: Some(4.0),
                },
                MarkerContract {
                    id: 9,
                    label: "Verse".to_string(),
                    beat: 8.0,
                    color: String::new(),
                    end_beat: None,
                },
            ],
            "marker ids, colors, and range ends must round-trip"
        );
        assert!(loaded.cycle_enabled, "cycle must round-trip: {loaded:?}");
        assert_eq!(loaded.cycle_start_sample, 96_000, "cycle start must round-trip");
        assert_eq!(loaded.cycle_end_sample, 288_000, "cycle end must round-trip");
        assert_eq!(
            loaded.repeat_sections,
            vec![
                crate::project_contracts::RepeatSectionContract {
                    id: 3,
                    start_beat: 4.0,
                    end_beat: 12.0,
                },
                crate::project_contracts::RepeatSectionContract {
                    id: 7,
                    start_beat: 16.0,
                    end_beat: 32.0,
                },
            ],
            "authored repeat sections must round-trip with ids"
        );

        // Second cycle must be a fixed point: exporting the imported
        // document and importing that again changes nothing further.
        let archive2 = root.join("second.dawproject");
        export_dawproject_file(&loaded, &destination, &archive2).unwrap();
        let destination2 = root.join("imported2.hirari");
        import_dawproject_file(&archive2, &destination2, 48_000.0).unwrap();
        let loaded2 = ProjectDocument::load(destination2.to_str().unwrap()).unwrap();
        assert_eq!(
            loaded2.markers, loaded.markers,
            "markers must be unchanged by the second cycle"
        );
        let authored2 = loaded2
            .regions
            .iter()
            .find(|candidate| candidate.name == "Vox")
            .expect("authored region survives the second cycle");
        assert_eq!(
            authored2.id, 41,
            "authored clip id must be unchanged by the second cycle: {authored2:?}"
        );
        assert!(
            authored2.reverse && authored2.loop_count == 3,
            "reversed/looped clip must be unchanged by the second cycle: {authored2:?}"
        );
        assert_eq!(
            authored2.source_length, 4_800,
            "authored source length must be unchanged by the second cycle: {authored2:?}"
        );
        assert!(
            (authored2.warp_ratio - 1.25).abs() < 1e-9,
            "authored warp ratio must be unchanged by the second cycle: {authored2:?}"
        );
        let plain2 = loaded2
            .regions
            .iter()
            .find(|candidate| candidate.name == "Plain")
            .expect("plain region survives the second cycle");
        assert_eq!(
            plain2.id, 97,
            "plain clip id must be unchanged by the second cycle: {plain2:?}"
        );
        assert!(
            !plain2.reverse
                && plain2.loop_count == 1
                && (plain2.warp_ratio - 1.0).abs() < 1e-9,
            "plain region must stay forward/single-pass/unwarped in the second cycle: {plain2:?}"
        );
        assert_eq!(
            plain2.source_length, 4_800,
            "plain source length must be unchanged by the second cycle: {plain2:?}"
        );
        let archive3 = root.join("third.dawproject");
        export_dawproject_file(&loaded2, &destination2, &archive3).unwrap();
        assert_eq!(
            fs::read(&archive2).unwrap(),
            fs::read(&archive3).unwrap(),
            "DAWproject export/import must reach a byte-stable fixed point"
        );
        let _ = fs::remove_dir_all(&root);
    }
