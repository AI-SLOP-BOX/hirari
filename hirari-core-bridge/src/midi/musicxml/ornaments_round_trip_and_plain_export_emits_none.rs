

    #[test]
    fn ornaments_round_trip_and_plain_export_emits_none() {
        // Batch 512: ornament codes export as <ornaments>
        // notations and parse back onto the same notes.
        let mut parts = export_part();
        parts[0].notes[0].ornament = 1;
        parts[0].notes[1].ornament = 2;
        parts[0].notes[2].ornament = 3;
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
                    ottava: 0,
                    ornament: 4,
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
                    ottava: 0,
                    ornament: 5,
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
                    start_beat: 2.0,
                    length_beats: 1.0,
                    pitch: 52,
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
                    ornament: 6,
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
                    start_beat: 3.0,
                    length_beats: 1.0,
                    pitch: 53,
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
                    ornament: 7,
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
        let xml = export_musicxml(&parts, &[], &[], "Ornaments", &[], &KeySignatureContract::default(), &[]).unwrap();
        for needle in [
            "<ornaments><trill-mark/></ornaments>",
            "<ornaments><turn/></ornaments>",
            "<ornaments><inverted-turn/></ornaments>",
            "<ornaments><mordent/></ornaments>",
            "<ornaments><inverted-mordent/></ornaments>",
            "<ornaments><shake/></ornaments>",
            "<ornaments><schleifer/></ornaments>",
        ] {
            assert!(xml.contains(needle), "{needle} missing:\n{xml}");
        }
        let score = parse_musicxml(&xml).unwrap();
        let ornaments = |part: usize| {
            score.parts[part]
                .notes
                .iter()
                .map(|note| note.ornament)
                .collect::<Vec<_>>()
        };
        assert_eq!(ornaments(0), vec![1, 2, 3]);
        assert_eq!(ornaments(1), vec![4, 5, 6, 7]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("ornaments"), "ornament-free export:\n{plain}");
    }

    #[test]
    fn ornaments_import_maps_elements_and_unknown_reads_none() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><ornaments><trill-mark/></ornaments></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><ornaments><turn/></ornaments></notations></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><ornaments><shake/></ornaments></notations></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><ornaments><schleifer/></ornaments></notations></note>
<note><pitch><step>G</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><ornaments><wavy-line/></ornaments></notations></note>
<note><pitch><step>A</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let ornaments: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.ornament)
            .collect();
        assert_eq!(ornaments, vec![1, 2, 6, 7, 0, 0]);
    }

    #[test]
    fn arpeggio_round_trip_and_plain_export_emits_none() {
        // Batch 514: the arpeggio flag exports as <arpeggiate/>
        // inside notations and parses back onto the note.
        let mut parts = export_part();
        parts[0].notes[1].arpeggio = true;
        let xml = export_musicxml(&parts, &[], &[], "Arp", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<arpeggiate/>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.arpeggio)
            .collect();
        assert_eq!(flags, vec![false, true, false]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("arpeggiate"), "arpeggio-free export:\n{plain}");
    }

    #[test]
    fn arpeggiate_import_maps_onto_note() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><arpeggiate type="up"/></notations></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.arpeggio)
            .collect();
        assert_eq!(flags, vec![true, false]);
    }

    #[test]
    fn tremolo_round_trip_and_plain_export_emits_none() {
        // Batch 516: slash counts export as <tremolo> notations
        // and parse back onto the same notes.
        let mut parts = export_part();
        parts[0].notes[0].tremolo = 1;
        parts[0].notes[1].tremolo = 3;
        let xml = export_musicxml(&parts, &[], &[], "Trem", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<tremolo type=\"single\">1</tremolo>"), "{xml}");
        assert!(xml.contains("<tremolo type=\"single\">3</tremolo>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let counts: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.tremolo)
            .collect();
        assert_eq!(counts, vec![1, 3, 0]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("tremolo"), "tremolo-free export:\n{plain}");
    }

    #[test]
    fn tremolo_import_maps_types_and_ignores_start_stop() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><tremolo type="single">2</tremolo></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><tremolo type="double"/></notations></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><tremolo type="start">3</tremolo></notations></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let counts: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.tremolo)
            .collect();
        assert_eq!(counts, vec![2, 2, 0, 0]);
    }

    #[test]
    fn glissando_round_trip_and_plain_export_emits_none() {
        // Batch 517: glissando span roles export as <glissando>
        // notations and parse back onto the same notes.
        let mut parts = export_part();
        parts[0].notes[0].gliss_start = true;
        parts[0].notes[2].gliss_end = true;
        let xml = export_musicxml(&parts, &[], &[], "Gliss", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<glissando type=\"start\"/>"), "{xml}");
        assert!(xml.contains("<glissando type=\"stop\"/>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let flags: Vec<(bool, bool)> = score.parts[0]
            .notes
            .iter()
            .map(|note| (note.gliss_start, note.gliss_end))
            .collect();
        assert_eq!(flags, vec![(true, false), (false, false), (false, true)]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("glissando"), "glissando-free export:\n{plain}");
    }

    #[test]
    fn glissando_import_maps_start_and_stop() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><glissando type="start"/></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><glissando type="stop"/></notations></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let flags: Vec<(bool, bool)> = score.parts[0]
            .notes
            .iter()
            .map(|note| (note.gliss_start, note.gliss_end))
            .collect();
        assert_eq!(flags, vec![(true, false), (false, false), (false, true)]);
    }

    #[test]
    fn cue_round_trip_and_plain_export_emits_none() {
        // Batch 518: cue notes export <cue/> and parse back.
        let mut parts = export_part();
        parts[0].notes[1].cue = true;
        let xml = export_musicxml(&parts, &[], &[], "Cue", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(xml.matches("<cue/>").count(), 1, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.cue)
            .collect();
        assert_eq!(flags, vec![false, true, false]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("<cue"), "cue-free export:\n{plain}");
    }

    #[test]
    fn cue_import_maps_note_element() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><cue/><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.cue)
            .collect();
        assert_eq!(flags, vec![true, false]);
    }

    #[test]
    fn harmonic_round_trip_and_plain_export_emits_none() {
        // Batch 519: harmonic notes export <notehead>diamond
        // and parse back; other noteheads read as normal.
        let mut parts = export_part();
        parts[0].notes[1].harmonic = true;
        let xml = export_musicxml(&parts, &[], &[], "Harm", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(xml.matches("<notehead>diamond</notehead>").count(), 1, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.harmonic)
            .collect();
        assert_eq!(flags, vec![false, true, false]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("notehead"), "harmonic-free export:\n{plain}");
    }

    #[test]
    fn harmonic_import_maps_diamond_notehead_only() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead>diamond</notehead></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead>slash</notehead></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.harmonic)
            .collect();
        assert_eq!(flags, vec![true, false]);
    }

    #[test]
    fn fingering_round_trip_and_plain_export_emits_none() {
        // Batch 522: fingering digits export inside
        // articulations and parse back onto the same notes.
        let mut parts = export_part();
        parts[0].notes[0].fingering = 3;
        parts[0].notes[0].breath = true;
        parts[0].notes[2].fingering = 5;
        let xml = export_musicxml(&parts, &[], &[], "Finger", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(
            xml.contains("<articulations><breath-mark/><fingering>3</fingering></articulations>"),
            "{xml}"
        );
        assert!(xml.contains("<fingering>5</fingering>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let digits: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.fingering)
            .collect();
        assert_eq!(digits, vec![3, 0, 5]);
        assert!(score.parts[0].notes[0].breath);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("fingering"), "fingering-free export:\n{plain}");
    }

    #[test]
    fn fingering_import_maps_first_digit_and_clamps() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><articulations><fingering>4</fingering><fingering>2</fingering></articulations></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><articulations><fingering>9</fingering></articulations></notations></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let digits: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.fingering)
            .collect();
        assert_eq!(digits, vec![4, 5]);
    }

    #[test]
    fn let_ring_round_trip_and_plain_export_emits_none() {
        // Batch 526: let-ring marks export as <laissez-vibrer/>
        // notations and parse back onto the same notes.
        let mut parts = export_part();
        parts[0].notes[1].let_ring = true;
        let xml = export_musicxml(&parts, &[], &[], "LetRing", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(xml.matches("<laissez-vibrer/>").count(), 1, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.let_ring)
            .collect();
        assert_eq!(flags, vec![false, true, false]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("laissez"), "let-ring-free export:\n{plain}");
    }

    #[test]
    fn let_ring_import_maps_notation_element() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><laissez-vibrer/></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.let_ring)
            .collect();
        assert_eq!(flags, vec![true, false]);
    }

    #[test]
    fn slash_head_round_trip_and_plain_export_emits_none() {
        // Batch 531: slash heads export <notehead>slash and
        // parse back; harmonic diamond wins when both set.
        let mut parts = export_part();
        parts[0].notes[0].slash_head = true;
        parts[0].notes[1].slash_head = true;
        parts[0].notes[1].harmonic = true;
        let xml = export_musicxml(&parts, &[], &[], "Slash", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(xml.matches("<notehead>slash</notehead>").count(), 1, "{xml}");
        assert_eq!(xml.matches("<notehead>diamond</notehead>").count(), 1, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let slash: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.slash_head)
            .collect();
        let harmonic: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.harmonic)
            .collect();
        assert_eq!(slash, vec![true, false, false]);
        assert_eq!(harmonic, vec![false, true, false]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("notehead"), "notehead-free export:\n{plain}");
    }

    #[test]
    fn slash_head_import_maps_notehead_value() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead>slash</notehead></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead>diamond</notehead></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let slash: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.slash_head)
            .collect();
        let harmonic: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.harmonic)
            .collect();
        assert_eq!(slash, vec![true, false]);
        assert_eq!(harmonic, vec![false, true]);
    }

    #[test]
    fn string_number_round_trip_and_plain_export_emits_none() {
        // Batch 532: string numbers export as technical
        // <string> notations and parse back onto the notes.
        let mut parts = export_part();
        parts[0].notes[0].string_number = 4;
        parts[0].notes[2].string_number = 6;
        let xml = export_musicxml(&parts, &[], &[], "Strings", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<technical><string>4</string></technical>"), "{xml}");
        assert!(xml.contains("<technical><string>6</string></technical>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let digits: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.string_number)
            .collect();
        assert_eq!(digits, vec![4, 0, 6]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("<technical>"), "string-free export:\n{plain}");
    }

    #[test]
    fn string_number_import_maps_first_and_clamps() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><technical><string>3</string><string>5</string></technical></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><technical><string>9</string></technical></notations></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let digits: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.string_number)
            .collect();
        assert_eq!(digits, vec![3, 6]);
    }

    #[test]
    fn parenthesized_round_trip_and_plain_export_emits_none() {
        // Parenthesized heads export as <notehead
        // parentheses="yes"> (over the normal/diamond head
        // text) and parse back; plain notes emit nothing.
        let mut parts = export_part();
        parts[0].notes[0].parenthesized = true;
        parts[0].notes[1].parenthesized = true;
        parts[0].notes[1].harmonic = true;
        parts[0].notes[2].slash_head = true;
        let xml = export_musicxml(&parts, &[], &[], "Paren", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(xml.matches("<notehead parentheses=\"yes\">normal</notehead>").count(), 1, "{xml}");
        assert_eq!(xml.matches("<notehead parentheses=\"yes\">diamond</notehead>").count(), 1, "{xml}");
        assert_eq!(xml.matches("<notehead>slash</notehead>").count(), 1, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let paren: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.parenthesized)
            .collect();
        let harmonic: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.harmonic)
            .collect();
        let slash: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.slash_head)
            .collect();
        assert_eq!(paren, vec![true, true, false]);
        assert_eq!(harmonic, vec![false, true, false]);
        assert_eq!(slash, vec![false, false, true]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("parentheses"), "paren-free export:\n{plain}");
    }

    #[test]
    fn parenthesized_import_maps_notehead_attribute() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead parentheses="yes">normal</notehead></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead parentheses="yes">slash</notehead></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead parentheses="no">diamond</notehead></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let paren: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.parenthesized)
            .collect();
        let slash: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.slash_head)
            .collect();
        let harmonic: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.harmonic)
            .collect();
        assert_eq!(paren, vec![true, true, false, false]);
        assert_eq!(slash, vec![false, true, false, false]);
        assert_eq!(harmonic, vec![false, false, true, false]);
    }

    #[test]
    fn stem_up_round_trip_and_plain_export_emits_none() {
        // Stem overrides export as <stem>up|down</stem>
        // (after the notehead, before notations) and parse
        // back; auto (None) notes emit nothing.
        let mut parts = export_part();
        parts[0].notes[0].stem_up = Some(true);
        parts[0].notes[1].stem_up = Some(false);
        let xml = export_musicxml(&parts, &[], &[], "Stem", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(xml.matches("<stem>up</stem>").count(), 1, "{xml}");
        assert_eq!(xml.matches("<stem>down</stem>").count(), 1, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let stems: Vec<Option<bool>> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.stem_up)
            .collect();
        assert_eq!(stems, vec![Some(true), Some(false), None]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("<stem>"), "stem-free export:\n{plain}");
    }

    #[test]
    fn stem_up_import_maps_stem_element() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><stem>up</stem></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><stem>down</stem><type>quarter</type></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><stem>none</stem></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let stems: Vec<Option<bool>> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.stem_up)
            .collect();
        assert_eq!(stems, vec![Some(true), Some(false), None, None]);
    }

    #[test]
    fn malformed_containers_and_text_are_rejected() {
        assert!(parse_musicxml_bytes(b"PK\x03\x04garbage").is_err());
        assert!(parse_musicxml_bytes(&[0xff, 0xfe, 0x00, 0x01]).is_err());
        assert!(parse_musicxml_bytes(b"").is_err());
    }
