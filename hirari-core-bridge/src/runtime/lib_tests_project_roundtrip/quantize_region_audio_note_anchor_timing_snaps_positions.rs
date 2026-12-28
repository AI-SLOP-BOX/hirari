

// Anchor timing quantization: anchor positions snap to the beat grid
// through the tempo map as one undo step.
#[test]
fn quantize_region_audio_note_anchor_timing_snaps_positions() {
    let fixture = CoreProjectLoadFixture::new("anchor-timing-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_tempo(120.0));
    let wav = fixture.directory.join("anchor-timing-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    for position in [0.12, 0.28, 0.9] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, 10.0, 0.0));
    }
    let positions = |fixture: &CoreProjectLoadFixture| {
        // Anchors at the segment start (0.0 after snapping) may be
        // merged by normalization; read through the layout instead.
        fixture.document().regions[0].audio_note_segments[0]
            .anchors
            .iter()
            .map(|anchor| anchor.position_seconds)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_anchor_timing(audio, region_id, 0.0),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_anchor_timing(audio, region_id, 0.5),
        Some(3)
    );
    assert_eq!(positions(&fixture), vec![0.0, 0.25, 1.0]);

    fixture.core.undo();
    assert_eq!(positions(&fixture), vec![0.12, 0.28, 0.9], "quantize must undo in one step");
}

// Batch 453: notation voice persists on the note contract
// (additive field): voice 2..4 notes serialize with `"voice":n`,
// voice 1 (and legacy documents without the field) stay
// byte-identical, and validate() bounds the range.
#[test]
fn note_voice_persists_and_validates() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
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
    
        muted: false,};
    assert!(note.validate().is_ok());
    // Voice 1 (0) is skipped on serialize — legacy bytes unchanged.
    let plain = serde_json::to_string(&note).unwrap();
    assert!(!plain.contains("\"voice\""), "voice 1 must not serialize: {plain}");
    // Voice 3 (stored 2) serializes and round-trips.
    note.voice = 2;
    assert!(note.validate().is_ok());
    let voiced = serde_json::to_string(&note).unwrap();
    assert!(voiced.contains("\"voice\":2"), "voice must serialize: {voiced}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&voiced).unwrap();
    assert_eq!(back.voice, 2);
    // Out-of-range voices refuse at validation.
    note.voice = 4;
    assert!(note.validate().is_err(), "voice 5 (stored 4) must refuse");
    // A legacy document without the field loads as voice 1.
    let legacy = voiced.replace(",\"voice\":2", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.voice, 0);
}

// Batch 456: the grace flag persists on the note contract
// (additive field): grace notes serialize with `"grace":true`,
// plain notes (and legacy documents without the field) stay
// byte-identical and load as non-grace.
#[test]
fn note_grace_persists_and_legacy_loads_plain() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(!plain.contains("\"grace\""), "plain note must not serialize grace: {plain}");
    note.grace = true;
    let graced = serde_json::to_string(&note).unwrap();
    assert!(graced.contains("\"grace\":true"), "grace must serialize: {graced}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&graced).unwrap();
    assert!(back.grace);
    // A legacy document without the field loads as non-grace.
    let legacy = graced.replace(",\"grace\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.grace);
}

// Batch 479: the stem-up override persists on the note contract
// (additive field): Some(true/false) serialize, None (and legacy
// documents without the field) stay byte-identical / load as None.
#[test]
fn note_stem_up_persists_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(!plain.contains("\"stem_up\""), "auto must not serialize: {plain}");
    note.stem_up = Some(true);
    let up = serde_json::to_string(&note).unwrap();
    assert!(up.contains("\"stem_up\":true"), "{up}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&up).unwrap();
    assert_eq!(back.stem_up, Some(true));
    note.stem_up = Some(false);
    let down = serde_json::to_string(&note).unwrap();
    assert!(down.contains("\"stem_up\":false"), "{down}");
    let legacy = down.replace(",\"stem_up\":false", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.stem_up, None);
}

// Batch 495: the fermata flag persists on the note contract
// (additive field): fermata notes serialize with
// `"fermata":true`, plain notes (and legacy documents without
// the field) stay byte-identical and load as unmarked.
#[test]
fn note_fermata_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(!plain.contains("\"fermata\""), "plain note must not serialize fermata: {plain}");
    note.fermata = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"fermata\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.fermata);
    let legacy = marked.replace(",\"fermata\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.fermata);
}

// Batch 496: slur flags persist on the note contract
// (additive fields): set flags serialize, unset stays
// byte-identical, legacy documents load unmarked.
#[test]
fn note_slur_flags_persist_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("slur"),
        "plain note must not serialize slur flags: {plain}"
    );
    note.slur_start = true;
    note.slur_end = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(
        marked.contains("\"slur_start\":true") && marked.contains("\"slur_end\":true"),
        "{marked}"
    );
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.slur_start && back.slur_end);
    let legacy = marked
        .replace(",\"slur_start\":true", "")
        .replace(",\"slur_end\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.slur_start && !legacy_note.slur_end);
}

// Batch 498: the hairpin role persists on the note contract
// (additive field): nonzero roles serialize, zero stays
// byte-identical, legacy documents load as none, and validate
// bounds the role to 0..=4.
#[test]
fn note_hairpin_role_persists_validates_bounds_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("hairpin"),
        "plain note must not serialize hairpin: {plain}"
    );
    assert!(note.validate().is_ok());
    note.hairpin = 1;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"hairpin\":1"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert_eq!(back.hairpin, 1);
    let legacy = marked.replace(",\"hairpin\":1", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.hairpin, 0);
    note.hairpin = 5;
    assert!(note.validate().is_err(), "role 5 must refuse validation");
}

// Batch 499: the breath flag persists on the note contract
// (additive field): marked notes serialize with
// `"breath":true`, plain notes (and legacy documents without
// the field) stay byte-identical and load as unmarked.
#[test]
fn note_breath_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("\"breath\""),
        "plain note must not serialize breath: {plain}"
    );
    note.breath = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"breath\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.breath);
    let legacy = marked.replace(",\"breath\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.breath);
}

// Batch 502: the ottava role persists on the note contract
// (additive field): nonzero roles serialize, zero stays
// byte-identical, legacy documents load as none, and validate
// bounds the role to 0..=4.
#[test]
fn note_ottava_role_persists_validates_bounds_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 76,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("ottava"),
        "plain note must not serialize ottava: {plain}"
    );
    assert!(note.validate().is_ok());
    note.ottava = 1;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"ottava\":1"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert_eq!(back.ottava, 1);
    let legacy = marked.replace(",\"ottava\":1", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.ottava, 0);
    // Batch 600: two-octave roles 5..=8 are valid; 9 refuses.
    note.ottava = 8;
    assert!(note.validate().is_ok(), "role 8 (15mb end) must validate");
    note.ottava = 9;
    assert!(note.validate().is_err(), "role 9 must refuse validation");
}

// Batch 511: the ornament mark persists on the note contract
// (additive field): nonzero marks serialize, zero stays
// byte-identical, legacy documents load as none, and validate
// bounds the mark to 0..=7.
#[test]
fn note_ornament_persists_validates_bounds_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("ornament"),
        "plain note must not serialize ornament: {plain}"
    );
    assert!(note.validate().is_ok());
    note.ornament = 2;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"ornament\":2"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert_eq!(back.ornament, 2);
    let legacy = marked.replace(",\"ornament\":2", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.ornament, 0);
    note.ornament = 6;
    assert!(note.validate().is_ok(), "ornament 6 (shake) must validate");
    note.ornament = 7;
    assert!(note.validate().is_ok(), "ornament 7 (schleifer) must validate");
    note.ornament = 8;
    assert!(note.validate().is_err(), "ornament 8 must refuse validation");
}

// Batch 514: the arpeggio flag persists on the note contract
// (additive field): marked notes serialize with
// `"arpeggio":true`, plain notes (and legacy documents without
// the field) stay byte-identical and load unmarked.
#[test]
fn note_arpeggio_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("\"arpeggio\""),
        "plain note must not serialize arpeggio: {plain}"
    );
    note.arpeggio = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"arpeggio\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.arpeggio);
    let legacy = marked.replace(",\"arpeggio\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.arpeggio);
}
