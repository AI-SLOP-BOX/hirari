

    #[test]
    fn repeat_range_round_trips_and_plain_exports_emit_none() {
        // Batch 571: a repeat range exports as forward/backward
        // <repeat> barlines snapped to containing bars and
        // parses back as the same range; plain exports emit
        // nothing and parse to None.
        let note = |start_beat: f64, pitch: u8| MusicXmlExportNote {
            start_beat,
            length_beats: 4.0,
            pitch,
            velocity: 84,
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
        };
        let parts = vec![MusicXmlExportPart {
            name: "Piano".to_owned(),
            notes: vec![note(0.0, 60), note(4.0, 62), note(8.0, 64), note(12.0, 65)],
        }];
        let xml = export_musicxml_with_repeat(
            &parts,
            &[],
            &[],
            "Repeat",
            &[],
            &KeySignatureContract::default(),
            &[],
            &[(4.0, 12.0)],
        )
        .unwrap();
        assert!(
            xml.contains("<barline location=\"left\"><repeat direction=\"forward\"/></barline>"),
            "forward repeat at bar 2: {xml}"
        );
        assert!(
            xml.contains("<barline location=\"right\"><repeat direction=\"backward\"/></barline>"),
            "backward repeat at bar 3 end: {xml}"
        );
        let score = parse_musicxml(&xml).unwrap();
        assert_eq!(score.repeat_range, Some((4.0, 12.0)), "range round-trips");

        // Compressed twin carries it too.
        let mxl = export_musicxml_mxl_with_repeat(
            &parts,
            &[],
            &[],
            "Repeat",
            &[],
            &KeySignatureContract::default(),
            &[],
            &[(4.0, 12.0)],
        )
        .unwrap();
        assert_eq!(
            parse_musicxml_bytes(&mxl).unwrap().repeat_range,
            Some((4.0, 12.0))
        );

        // Plain export: no repeat elements, parses to None.
        let plain = export_musicxml(
            &parts,
            &[],
            &[],
            "Plain",
            &[],
            &KeySignatureContract::default(),
            &[],
        )
        .unwrap();
        assert!(!plain.contains("<repeat"), "plain: {plain}");
        assert_eq!(parse_musicxml(&plain).unwrap().repeat_range, None);

        // Invalid ranges are refused.
        assert!(export_musicxml_with_repeat(
            &parts,
            &[],
            &[],
            "Bad",
            &[],
            &KeySignatureContract::default(),
            &[],
            &[(12.0, 4.0)],
        )
        .is_err());
        assert!(export_musicxml_with_repeat(
            &parts,
            &[],
            &[],
            "Bad",
            &[],
            &KeySignatureContract::default(),
            &[],
            &[(-1.0, 4.0)],
        )
        .is_err());

        // Backward-only reads from beat 0 (conventional).
        let hand = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>P</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<barline location="right"><repeat direction="backward"/></barline>
</measure>
</part></score-partwise>"#;
        assert_eq!(
            parse_musicxml(hand).unwrap().repeat_range,
            Some((0.0, 4.0)),
            "backward-only repeats from the top"
        );

        // Batch 589: every complete pair is collected in order.
        let two_pairs = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>P</part-name></score-part></part-list>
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
        let two = parse_musicxml(two_pairs).unwrap();
        assert_eq!(two.repeat_range, Some((0.0, 8.0)), "first pair drives the cycle range");
        assert_eq!(
            two.repeat_ranges,
            vec![(0.0, 8.0), (8.0, 16.0)],
            "all complete pairs collected in order"
        );

        // Batch 590: writing several ranges emits one barline
        // pair per range and parses back to the same list.
        let multi = export_musicxml_with_repeat(
            &parts,
            &[],
            &[],
            "Multi",
            &[],
            &KeySignatureContract::default(),
            &[],
            &[(0.0, 8.0), (8.0, 16.0)],
        )
        .unwrap();
        assert_eq!(
            parse_musicxml(&multi).unwrap().repeat_ranges,
            vec![(0.0, 8.0), (8.0, 16.0)],
            "multi-range export round-trips"
        );
    }

    #[test]
    fn transpose_shifts_written_pitches_to_sounding() {
        // Batch 599: <transpose><chromatic> shifts following
        // pitched notes (per part, changeable mid-part);
        // unpitched display pitches are not shifted.
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Clarinet</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time><transpose><diatonic>-1</diatonic><chromatic>-2</chromatic></transpose></attributes>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<unpitched><display-step>B</display-step><display-octave>4</display-octave></unpitched>
<note><unpitched><display-step>B</display-step><display-octave>4</display-octave></unpitched><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="2"><attributes><transpose><chromatic>3</chromatic></transpose></attributes>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let pitches: Vec<u8> = score.parts[0].notes.iter().map(|note| note.pitch).collect();
        assert_eq!(pitches.len(), 3, "notes: {:?}", score.parts[0].notes);
        assert_eq!(pitches[0], 60, "written D4 sounds C4 under chromatic -2");
        assert_eq!(pitches[2], 65, "written D4 sounds F4 after the +3 change");
        assert_ne!(pitches[1], 60, "unpitched display pitch is not transposed");
    }

    #[test]
    fn hairpin_wedges_round_trip_and_plain_notes_emit_none() {
        // Batch 500: crescendo/decrescendo span roles export as
        // <wedge> directions and parse back onto the same notes;
        // role-free parts emit no wedge at all.
        let mut parts = export_part();
        parts[0].notes[0].hairpin = 1;
        parts[0].notes[2].hairpin = 2;
        parts.push(MusicXmlExportPart {
            name: "Bass".to_owned(),
            notes: vec![
                MusicXmlExportNote {
                    start_beat: 0.0,
                    length_beats: 1.0,
                    pitch: 48,
                    velocity: 84,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 3,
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
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
                MusicXmlExportNote {
                    start_beat: 1.0,
                    length_beats: 1.0,
                    pitch: 50,
                    velocity: 84,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 4,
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
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
            ],
        });
        let xml = export_musicxml(&parts, &[], &[], "Wedges", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<wedge type=\"crescendo\"/>"), "{xml}");
        assert!(xml.contains("<wedge type=\"decrescendo\"/>"), "{xml}");
        assert_eq!(xml.matches("<wedge type=\"stop\"/>").count(), 2, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let roles = |part: usize| {
            score.parts[part]
                .notes
                .iter()
                .map(|note| note.hairpin)
                .collect::<Vec<_>>()
        };
        assert_eq!(roles(0), vec![1, 0, 2]);
        assert_eq!(roles(1), vec![3, 4]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("wedge"), "hairpin-free export:\n{plain}");
    }

    #[test]
    fn wedge_import_maps_spans_and_stop_wins_shared_boundary() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<direction><direction-type><wedge type="stop"/></direction-type></direction>
<direction><direction-type><wedge type="crescendo"/></direction-type></direction>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<direction><direction-type><wedge type="stop"/></direction-type></direction>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<direction><direction-type><wedge type="decrescendo"/></direction-type></direction>
<direction><direction-type><wedge type="stop"/></direction-type></direction>
<note><pitch><step>G</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>A</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let roles: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.hairpin)
            .collect();
        // Unmatched leading stop ignored; crescendo 1->2 over
        // C..E; decrescendo start + stop both land on G, and the
        // stop wins the shared boundary (one role per note).
        assert_eq!(roles, vec![1, 0, 2, 0, 4, 0]);
    }

    #[test]
    fn notation_marks_round_trip_and_plain_notes_emit_none() {
        // Batch 501: fermata / breath-mark / slur notations ride
        // one <notations> element and parse back onto the notes.
        let mut parts = export_part();
        parts[0].notes[0].fermata = true;
        parts[0].notes[1].breath = true;
        parts[0].notes[2].slur_start = true;
        parts[0].notes[2].slur_end = true;
        let xml = export_musicxml(&parts, &[], &[], "Marks", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<fermata/>"), "{xml}");
        assert!(xml.contains("<breath-mark/>"), "{xml}");
        assert!(xml.contains("<slur type=\"stop\"/>"), "{xml}");
        assert!(xml.contains("<slur type=\"start\"/>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let flags: Vec<(bool, bool, bool, bool)> = score.parts[0]
            .notes
            .iter()
            .map(|note| (note.fermata, note.breath, note.slur_start, note.slur_end))
            .collect();
        assert_eq!(
            flags,
            vec![
                (true, false, false, false),
                (false, true, false, false),
                (false, false, true, true),
            ]
        );

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(
            !plain.contains("fermata") && !plain.contains("breath-mark") && !plain.contains("<slur"),
            "mark-free export:\n{plain}"
        );
    }

    #[test]
    fn notations_import_maps_marks_and_ignores_placement_types() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><fermata type="inverted"/></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><slur type="start"/><articulations><breath-mark/></articulations></notations></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><slur type="stop"/></notations></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let flags: Vec<(bool, bool, bool, bool)> = score.parts[0]
            .notes
            .iter()
            .map(|note| (note.fermata, note.breath, note.slur_start, note.slur_end))
            .collect();
        assert_eq!(
            flags,
            vec![
                (true, false, false, false),
                (false, true, true, false),
                (false, false, false, true),
                (false, false, false, false),
            ]
        );
    }

    #[test]
    fn ottava_octave_changes_round_trip_and_plain_notes_emit_none() {
        // Batch 503: ottava roles export as <octave-change>
        // directions and parse back onto the same notes.
        let mut parts = export_part();
        parts[0].notes[0].ottava = 5;
        parts[0].notes[2].ottava = 6;
        parts.push(MusicXmlExportPart {
            name: "Bass".to_owned(),
            notes: vec![
                MusicXmlExportNote {
                    start_beat: 0.0,
                    length_beats: 1.0,
                    pitch: 48,
                    velocity: 84,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                    ottava: 7,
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
                },
                MusicXmlExportNote {
                    start_beat: 1.0,
                    length_beats: 1.0,
                    pitch: 50,
                    velocity: 84,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                    ottava: 8,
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
                },
            ],
        });
        let xml = export_musicxml(&parts, &[], &[], "Ottava", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<octave-change type=\"15ma\"/>"), "{xml}");
        assert!(xml.contains("<octave-change type=\"15mb\"/>"), "{xml}");
        assert_eq!(xml.matches("<octave-change type=\"stop\"/>").count(), 2, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let roles = |part: usize| {
            score.parts[part]
                .notes
                .iter()
                .map(|note| note.ottava)
                .collect::<Vec<_>>()
        };
        assert_eq!(roles(0), vec![5, 0, 6]);
        assert_eq!(roles(1), vec![7, 8]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("octave-change"), "ottava-free export:\n{plain}");
    }

    #[test]
    fn octave_change_import_maps_spans_and_stop_wins_shared_boundary() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<direction><direction-type><octave-change type="stop"/></direction-type></direction>
<direction><direction-type><octave-change type="up"/></direction-type></direction>
<note><pitch><step>C</step><octave>5</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>D</step><octave>5</octave></pitch><duration>1</duration><voice>1</voice></note>
<direction><direction-type><octave-change type="stop"/></direction-type></direction>
<note><pitch><step>E</step><octave>5</octave></pitch><duration>1</duration><voice>1</voice></note>
<direction><direction-type><octave-change type="down"/></direction-type></direction>
<direction><direction-type><octave-change type="stop"/></direction-type></direction>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>G</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let roles: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.ottava)
            .collect();
        // Unmatched leading stop ignored; up span 1->2 over
        // C..E; down start + stop both land on F and the stop
        // wins the shared boundary (one role per note).
        assert_eq!(roles, vec![1, 0, 2, 4, 0]);
    }

    #[test]
    fn harmony_round_trip_and_plain_export_emits_none() {
        // Batch 505: chord symbols export as <harmony> on part 0
        // and parse back with root/kind-derived intervals+names.
        let chords = vec![
            MusicXmlChordEvent {
                beat: 0.0,
                root: 60,
                intervals: vec![0, 4, 7],
                name: "C".to_owned(),
            },
            MusicXmlChordEvent {
                beat: 2.0,
                root: 69,
                intervals: vec![0, 3, 7],
                name: "Am".to_owned(),
            },
            MusicXmlChordEvent {
                beat: 3.0,
                root: 67,
                intervals: vec![0, 4, 7, 10],
                name: "G7".to_owned(),
            },
            MusicXmlChordEvent {
                beat: 1.0,
                root: 60,
                intervals: vec![0, 4, 7, 11, 14],
                name: "Cmaj9".to_owned(),
            },
            MusicXmlChordEvent {
                beat: 3.5,
                root: 67,
                intervals: vec![0, 4, 7, 10, 14],
                name: "G9".to_owned(),
            },
        ];
        let xml = export_musicxml(
            &export_part(),
            &[],
            &[],
            "Chords",
            &[],
            &KeySignatureContract::default(),
            &chords,
        )
        .unwrap();
        assert!(xml.contains("<harmony><root><root-step>C</root-step></root><kind>major</kind>"), "{xml}");
        assert!(xml.contains("<root-step>A</root-step></root><kind>minor</kind>"), "{xml}");
        assert!(xml.contains("<root-step>G</root-step></root><kind>dominant</kind>"), "{xml}");
        // Extensions beyond the kind base ride as `add` degrees
        // even with a named kind (9th = degree 9, alter 0).
        assert!(xml.contains("<kind>major-seventh</kind><degree><degree-value>9</degree-value><degree-alter>0</degree-alter><degree-type>add</degree-type></degree><offset>480</offset>"), "{xml}");
        assert!(xml.contains("<kind>dominant</kind><degree><degree-value>9</degree-value><degree-alter>0</degree-alter><degree-type>add</degree-type></degree><offset>1680</offset>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let round_tripped: Vec<(f64, u8, Vec<u8>, &str)> = score
            .chord_events
            .iter()
            .map(|event| (event.beat, event.root, event.intervals.clone(), event.name.as_str()))
            .collect();
        assert_eq!(
            round_tripped,
            vec![
                (0.0, 0, vec![0, 4, 7], "C"),
                (1.0, 0, vec![0, 4, 7, 11, 14], "Cmaj7"),
                (2.0, 9, vec![0, 3, 7], "Am"),
                (3.0, 7, vec![0, 4, 7, 10], "G7"),
                (3.5, 7, vec![0, 4, 7, 10, 14], "G7"),
            ]
        );

        let plain = export_musicxml(
            &export_part(),
            &[],
            &[],
            "Plain",
            &[],
            &KeySignatureContract::default(),
            &[],
        )
        .unwrap();
        assert!(!plain.contains("<harmony>"), "chord-free export:\n{plain}");
    }

    #[test]
    fn harmony_import_reads_degrees_skips_rootless_and_honors_offset() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<harmony><function>ii</function><kind>minor</kind></harmony>
<harmony><root><root-step>F</root-step><root-alter>1</root-alter></root><kind>other</kind><degree><degree-value>7</degree-value><degree-alter>-1</degree-alter><degree-type>add</degree-type></degree></harmony>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<harmony><root><root-step>G</root-step></root><kind>dominant</kind><offset>1</offset></harmony>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>2</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let events: Vec<(f64, u8, Vec<u8>, &str)> = score
            .chord_events
            .iter()
            .map(|event| (event.beat, event.root, event.intervals.clone(), event.name.as_str()))
            .collect();
        // Rootless <function> harmony skipped; F# other + b7
        // degree at beat 0; G7 at cursor 1 + offset 1 = beat 2.
        assert_eq!(
            events,
            vec![
                (0.0, 6, vec![0, 10], "F#"),
                (2.0, 7, vec![0, 4, 7, 10], "G7"),
            ]
        );
        // Kind derivation pins (superset matching; extensions
        // beyond the kind base become `add` degrees).
        assert_eq!(
            musicxml_chord_kind(&[0, 4, 7, 10, 14]),
            ("dominant", vec![(9, 0)])
        );
        assert_eq!(
            musicxml_chord_kind(&[0, 4, 7, 11, 14]),
            ("major-seventh", vec![(9, 0)])
        );
        assert_eq!(musicxml_chord_kind(&[0, 3, 6, 10]).0, "half-diminished");
        assert_eq!(musicxml_chord_kind(&[0, 5, 7]).0, "suspended-fourth");
        assert_eq!(musicxml_chord_kind(&[0, 7]).0, "power");
        assert_eq!(
            musicxml_chord_kind(&[0, 1, 6]),
            ("other", vec![(2, -1), (5, -1)])
        );
    }
