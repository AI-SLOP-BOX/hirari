#[test]
fn scale_suggestions_rank_the_track_notes_and_refuse_empty_tracks() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    let empty: serde_json::Value =
        serde_json::from_str(&core.suggest_scales_from_track_json(track, 3)).unwrap();
    assert_eq!(empty["ok"], false);
    assert_eq!(empty["code"], "midi_notes_not_found");
    let missing: serde_json::Value =
        serde_json::from_str(&core.suggest_scales_from_track_json(0, 3)).unwrap();
    assert_eq!(missing["code"], "invalid_track_id");
    let mut contracts = Vec::new();
    for (index, pitch) in [60u8, 62, 64, 65, 67, 69, 71].into_iter().enumerate() {
        let mut note = midi_contract(track, pitch, index as u64 * 480, "");
        note.length_samples = 240;
        contracts.push(note);
    }
    assert!(core.replace_midi_note_contracts(contracts, true));
    let report: serde_json::Value =
        serde_json::from_str(&core.suggest_scales_from_track_json(track, 3)).unwrap();
    assert_eq!(report["ok"], true);
    assert_eq!(report["notes"], 7);
    let suggestions = report["suggestions"].as_array().expect("suggestions array");
    assert_eq!(suggestions.len(), 3);
    assert_eq!(suggestions[0]["root"], 0);
    assert_eq!(suggestions[0]["root_name"], "C");
    assert_eq!(suggestions[0]["scale_index"], 0);
    assert_eq!(suggestions[0]["scale_name"], "Major");
    assert_eq!(suggestions[0]["outside_notes"], 0);
    assert!(suggestions
        .iter()
        .all(|suggestion| suggestion["outside_notes"].as_u64() == Some(0)));
}
