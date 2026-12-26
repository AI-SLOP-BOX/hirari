
    use super::*;

    fn export_part() -> Vec<MusicXmlExportPart> {
        vec![MusicXmlExportPart {
            name: "Piano".to_owned(),
            notes: vec![
                MusicXmlExportNote {
                    start_beat: 0.0,
                    length_beats: 1.0,
                    pitch: 60,
                    velocity: 84,
                    voice: 0,
                    lyric: "la".to_owned(),
                    grace: false,
                    hairpin: 0,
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
                    pitch: 64,
                    velocity: 100,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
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
                    start_beat: 2.0,
                    length_beats: 2.0,
                    pitch: 67,
                    velocity: 52,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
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
        }]
    }

    fn assert_round_tripped(score: &MusicXmlScore) {
        assert_eq!(score.parts.len(), 1);
        let notes = &score.parts[0].notes;
        assert_eq!(notes.len(), 3);
        assert_eq!(
            notes
                .iter()
                .map(|note| (note.pitch, note.velocity))
                .collect::<Vec<_>>(),
            vec![(60, 84), (64, 100), (67, 52)]
        );
        assert_eq!(notes[0].lyric, "la");
        assert!((notes[2].start_beat - 2.0).abs() < 1e-9);
        assert!((notes[2].length_beats - 2.0).abs() < 1e-9);
    }

    #[test]
    fn key_signature_round_trips_through_export_and_parse() {
        // Batches 465/478: the timeline exports into measure
        // attributes (first measure always, later changes at
        // their bars) and parses back as score events.
        let ev = |beat: f64, fifths: i8, minor: bool| {
            crate::project_contracts::KeySignatureEventContract { beat, fifths, minor }
        };
        let xml = export_musicxml(
            &export_part(),
            &[],
            &[],
            "Round Trip",
            &[ev(0.0, 2, true)],
            &KeySignatureContract::default(),
        &[])
        .unwrap();
        assert!(
            xml.contains("<key><fifths>2</fifths><mode>minor</mode></key>"),
            "key must export in the first attributes: {xml}"
        );
        let score = parse_musicxml(&xml).unwrap();
        assert_eq!(score.key_signature_events, vec![ev(0.0, 2, true)]);
        // The default export still declares C major explicitly,
        // which parses back as a beat-0 event.
        let xml = export_musicxml(
            &export_part(),
            &[],
            &[],
            "Round Trip",
            &[],
            &KeySignatureContract::default(),
        &[])
        .unwrap();
        assert!(xml.contains("<fifths>0</fifths>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        assert_eq!(score.key_signature_events, vec![ev(0.0, 0, false)]);
        // Mid-score change: G major at 0, Eb major at beat 4
        // (second bar) — both emit, both parse back.
        let parts = vec![MusicXmlExportPart {
            name: "Piano".to_owned(),
            notes: vec![
                MusicXmlExportNote {
                    start_beat: 0.0,
                    length_beats: 1.0,
                    pitch: 60,
                    velocity: 90,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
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
                    start_beat: 5.0,
                    length_beats: 1.0,
                    pitch: 62,
                    velocity: 90,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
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
        }];
        let events = [ev(0.0, 1, false), ev(4.0, -3, false)];
        let xml = export_musicxml(
            &parts,
            &[],
            &[],
            "Key Change",
            &events,
            &KeySignatureContract::default(),
        &[])
        .unwrap();
        assert!(xml.contains("<key><fifths>1</fifths>"), "{xml}");
        assert!(xml.contains("<key><fifths>-3</fifths>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        assert_eq!(score.key_signature_events, events.to_vec());
    }

    #[test]
    fn grace_notes_steal_time_on_import() {
        // Batch 470: graces never advance the cursor; they place
        // ending exactly at the following main onset. D carries a
        // written duration (2 ticks at divisions=4), F carries
        // none (type-derived 16th length).
        let xml = r#"<score-partwise><part-list><score-part id="P1"><part-name>P</part-name></score-part></part-list><part id="P1"><measure number="1"><attributes><divisions>4</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes><note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><type>quarter</type></note><note><grace/><pitch><step>D</step><octave>4</octave></pitch><duration>2</duration><type>eighth</type></note><note><grace/><chord/><pitch><step>E</step><octave>4</octave></pitch><duration>2</duration><type>eighth</type></note><note><grace/><pitch><step>F</step><octave>4</octave></pitch><type>16th</type></note><note><pitch><step>E</step><octave>4</octave></pitch><duration>4</duration><type>quarter</type></note></measure></part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let notes = &score.parts[0].notes;
        let spans: Vec<(u8, f64, f64, bool)> = notes
            .iter()
            .map(|note| (note.pitch, note.start_beat, note.length_beats, note.grace))
            .collect();
        assert_eq!(
            spans,
            vec![
                (60, 0.0, 1.0, false),
                (62, 0.25, 0.5, true),
                (64, 0.25, 0.5, true),
                (65, 0.75, 0.25, true),
                (64, 1.0, 1.0, false),
            ],
            "chord grace shares its group onset; groups stack backwards from the main onset at beat 1: {spans:?}"
        );
    }

    #[test]
    fn grace_round_trip_through_export_is_stable() {
        // Authored grace [0.75,1.0) before the main at 1.0 exports
        // with duration 0 + type sixteenth and re-imports at the
        // same span (steal semantics both ways).
        let parts = vec![MusicXmlExportPart {
            name: "Piano".to_owned(),
            notes: vec![
                MusicXmlExportNote {
                    start_beat: 0.0,
                    length_beats: 1.0,
                    pitch: 64,
                    velocity: 90,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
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
                    start_beat: 0.75,
                    length_beats: 0.25,
                    pitch: 62,
                    velocity: 90,
                    voice: 0,
                    lyric: String::new(),
                    grace: true,
                    hairpin: 0,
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
                    start_beat: 0.75,
                    length_beats: 0.25,
                    pitch: 65,
                    velocity: 90,
                    voice: 0,
                    lyric: String::new(),
                    grace: true,
                    hairpin: 0,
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
                    pitch: 67,
                    velocity: 90,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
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
        }];
        let xml = export_musicxml(
            &parts,
            &[],
            &[],
            "Grace Trip",
            &[],
            &KeySignatureContract::default(),
        &[])
        .unwrap();
        let grace_at = xml.find("<grace/>").expect("grace element exported");
        assert!(
            xml[grace_at..].contains("<duration>0</duration>"),
            "grace must write duration 0: {}",
            &xml[grace_at..grace_at + 220]
        );
        let score = parse_musicxml(&xml).unwrap();
        let spans: Vec<(u8, f64, f64, bool)> = score.parts[0]
            .notes
            .iter()
            .map(|note| (note.pitch, note.start_beat, note.length_beats, note.grace))
            .collect();
        assert_eq!(
            spans,
            vec![
                (64, 0.0, 1.0, false),
                (62, 0.75, 0.25, true),
                (65, 0.75, 0.25, true),
                (67, 1.0, 1.0, false),
            ],
            "grace chord round trip must be position-stable: {spans:?}"
        );
        assert!(
            xml.contains("<grace/><chord/>"),
            "the second grace mate must carry <chord/>: {xml}"
        );
    }

    #[test]
    fn plain_xml_round_trip_preserves_notes_and_emits_dynamics() {
        let xml = export_musicxml(&export_part(), &[], &[], "Round Trip", &[], &KeySignatureContract::default(), &[]).unwrap();
        // Velocities 84/100/52 map exactly onto mf/f/p markings.
        assert!(xml.contains("<dynamics><mf/></dynamics>"), "{xml}");
        assert!(xml.contains("<dynamics><f/></dynamics>"), "{xml}");
        assert!(xml.contains("<dynamics><p/></dynamics>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        assert_round_tripped(&score);
    }

    #[test]
    fn mxl_round_trip_via_bytes_and_file_and_is_deterministic() {
        let parts = export_part();
        let bytes = export_musicxml_mxl(&parts, &[], &[], "Round Trip", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"));
        // Deterministic: fixed timestamps, same input, same bytes.
        let again = export_musicxml_mxl(&parts, &[], &[], "Round Trip", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(bytes, again);

        let score = parse_musicxml_bytes(&bytes).unwrap();
        assert_round_tripped(&score);

        let path =
            std::env::temp_dir().join(format!("hirari-musicxml-test-{}.mxl", std::process::id()));
        fs::write(&path, &bytes).unwrap();
        let from_file = read_musicxml(&path).unwrap();
        assert_round_tripped(&from_file);
        let _ = fs::remove_file(&path);

        // Plain XML through the bytes entry point behaves the same.
        let xml = export_musicxml(&parts, &[], &[], "Round Trip", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_round_tripped(&parse_musicxml_bytes(xml.as_bytes()).unwrap());
    }

    #[test]
    fn dynamics_import_maps_markings_and_explicit_velocity_wins() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<direction><direction-type><dynamics><mf/></dynamics></direction-type></direction>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><velocity>50</velocity><voice>1</voice></note>
<direction><direction-type><dynamics><p/></dynamics></direction-type></direction>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
<measure number="2">
<note><pitch><step>G</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let velocities: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.velocity)
            .collect();
        // mf=84 for the first note, explicit 50 wins over the prevailing
        // mf, then p=52 from the second direction, persisting into
        // measure 2 (F is still in measure 1 after E; G opens measure 2).
        assert_eq!(velocities, vec![84, 50, 52, 52, 52]);
    }

    #[test]
    fn volta_endings_round_trip_and_plain_notes_emit_none() {
        // Batch 568: first/second ending roles export as
        // <ending> directions (start per span, stop at the
        // span end) and parse back onto every note inside the
        // span; role-free parts emit no ending at all.
        let note = |start_beat: f64, pitch: u8, volta: u8| MusicXmlExportNote {
            start_beat,
            length_beats: 2.0,
            pitch,
            velocity: 84,
            voice: 0,
            lyric: String::new(),
            grace: false,
            hairpin: 0,
            fermata: false,
            volta,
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
            notes: vec![
                note(0.0, 60, 1),
                note(2.0, 62, 0),
                note(4.0, 64, 2),
                note(6.0, 65, 0),
            ],
        }];
        let xml = export_musicxml(
            &parts,
            &[],
            &[],
            "Volta",
            &[],
            &KeySignatureContract::default(),
            &[],
        )
        .unwrap();
        assert!(
            xml.contains("<ending number=\"1\" type=\"start\"/>"),
            "first ending start: {xml}"
        );
        assert!(
            xml.contains("<ending number=\"2\" type=\"start\"/>"),
            "second ending start: {xml}"
        );
        assert_eq!(
            xml.matches("<ending type=\"stop\"/>").count(),
            2,
            "both endings stop exactly once: {xml}"
        );
        let score = parse_musicxml(&xml).unwrap();
        let voltas: Vec<(u8, u8)> = score.parts[0]
            .notes
            .iter()
            .map(|n| (n.pitch, n.volta))
            .collect();
        assert_eq!(
            voltas,
            vec![(60, 1), (62, 1), (64, 2), (65, 2)],
            "span notes carry their ending on re-import: {voltas:?}"
        );

        // Plain export emits no ending elements.
        let plain_parts = vec![MusicXmlExportPart {
            name: "Piano".to_owned(),
            notes: vec![note(0.0, 60, 0)],
        }];
        let plain_xml = export_musicxml(
            &plain_parts,
            &[],
            &[],
            "Plain",
            &[],
            &KeySignatureContract::default(),
            &[],
        )
        .unwrap();
        assert!(!plain_xml.contains("<ending"), "plain: {plain_xml}");

        // Hand-written stop-in-barline form also closes the span.
        let hand = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>P</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<direction><direction-type><ending number="1" type="start"/></direction-type></direction>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<barline><ending type="stop"/></barline>
</measure>
<measure number="2">
<note><pitch><step>D</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let hand_score = parse_musicxml(hand).unwrap();
        let hand_voltas: Vec<u8> = hand_score.parts[0]
            .notes
            .iter()
            .map(|n| n.volta)
            .collect();
        assert_eq!(hand_voltas, vec![1, 0], "barline stop closes the ending");
    }
