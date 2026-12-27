#[test]
fn detect_key_from_midi_track_identifies_major_and_minor_triads() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track_a = core.add_midi_track();
    let track_b = core.add_midi_track();
    let empty = core.add_midi_track();
    let mut notes = Vec::new();
    for round in 0..4u64 {
        for pitch in [60u8, 64, 67] {
            let mut note = midi_contract(track_a, pitch, round * 480, "");
            note.length_samples = 480;
            notes.push(note);
        }
        for pitch in [57u8, 60, 64] {
            let mut note = midi_contract(track_b, pitch, round * 480, "");
            note.length_samples = 480;
            notes.push(note);
        }
    }
    assert!(core.replace_midi_note_contracts(notes, true));

    let major: serde_json::Value =
        serde_json::from_str(&core.detect_key_from_midi_track_json(track_a)).expect("major json");
    assert_eq!(major["ok"], true);
    assert_eq!(major["root"], 0);
    assert_eq!(major["scale_type"], 0);
    assert_eq!(major["scale"], "major");
    assert!(major["confidence"].as_f64().expect("confidence") > 0.5);
    assert_eq!(major["notes"], 12);

    let minor: serde_json::Value =
        serde_json::from_str(&core.detect_key_from_midi_track_json(track_b)).expect("minor json");
    assert_eq!(minor["ok"], true);
    assert_eq!(minor["root"], 9);
    assert_eq!(minor["scale_type"], 1);
    assert_eq!(minor["scale"], "minor");
    assert!(minor["confidence"].as_f64().expect("confidence") > 0.5);

    let missing: serde_json::Value =
        serde_json::from_str(&core.detect_key_from_midi_track_json(empty))
            .expect("empty json");
    assert_eq!(missing["ok"], false);
    assert_eq!(missing["code"], "midi_notes_not_found");
    let invalid: serde_json::Value =
        serde_json::from_str(&core.detect_key_from_midi_track_json(0))
            .expect("invalid json");
    assert_eq!(invalid["ok"], false);
    assert_eq!(invalid["code"], "invalid_track_id");
}
