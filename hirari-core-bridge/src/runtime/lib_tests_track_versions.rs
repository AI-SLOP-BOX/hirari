#[test]
fn track_versions_capture_recall_delete_rename_are_track_scoped_and_undoable() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let track = core.add_midi_track();
    let other = core.add_midi_track();
    assert_ne!(track, 0);
    assert_ne!(other, 0);
    core.set_midi_note(track, 60, 100, 0, 480);
    core.set_midi_note(other, 72, 100, 0, 480);
    // Baseline v1 holds the current track notes and other tracks stay out.
    let json: serde_json::Value =
        serde_json::from_str(&core.track_versions_json(track)).expect("versions JSON");
    assert_eq!(json["ok"], true);
    assert_eq!(json["active"], 1);
    assert_eq!(json["versions"].as_array().expect("versions").len(), 1);
    assert_eq!(json["versions"][0]["note_count"], 1);
    assert_eq!(json["versions"][0]["name"], "Version 1");

    // Capture v2 after editing the track; v2 is active and named.
    core.set_midi_note(track, 64, 110, 480, 240);
    let v2 = core
        .capture_track_version(track, "Chorus take")
        .expect("capture succeeds");
    assert_eq!(v2, 2);
    let json: serde_json::Value =
        serde_json::from_str(&core.track_versions_json(track)).expect("versions JSON");
    assert_eq!(json["active"], 2);
    assert_eq!(json["versions"].as_array().expect("versions").len(), 2);
    assert_eq!(json["versions"][1]["name"], "Chorus take");
    assert_eq!(json["versions"][1]["note_count"], 2);

    // Recall v1 restores the one-note content only for this track, undoable.
    assert!(core.recall_track_version(track, 1));
    let notes = |track_id: u32| -> Vec<(u8, u64)> {
        core.scheduled_midi_notes
            .lock()
            .expect("notes lock")
            .iter()
            .filter(|note| note.track_id == track_id)
            .map(|note| (note.pitch, note.start_sample))
            .collect()
    };
    assert_eq!(notes(track), vec![(60, 0)]);
    assert_eq!(notes(other), vec![(72, 0)], "other track untouched");
    let json: serde_json::Value =
        serde_json::from_str(&core.track_versions_json(track)).expect("versions JSON");
    assert_eq!(json["active"], 1);
    core.undo();
    assert_eq!(notes(track).len(), 2, "recall is one undo step");
    // Recall v2 again and verify content.
    assert!(core.recall_track_version(track, 2));
    assert_eq!(notes(track), vec![(60, 0), (64, 480)]);

    // Rename validation and update.
    assert!(core.rename_track_version(track, 2, "Bridge"));
    let json: serde_json::Value =
        serde_json::from_str(&core.track_versions_json(track)).expect("versions JSON");
    assert_eq!(json["versions"][1]["name"], "Bridge");
    assert!(!core.rename_track_version(track, 2, "   "));
    assert!(!core.rename_track_version(track, 2, &"x".repeat(65)));

    // Deleting the active v2 falls back to v1 content; last version kept.
    assert!(core.delete_track_version(track, 2));
    let json: serde_json::Value =
        serde_json::from_str(&core.track_versions_json(track)).expect("versions JSON");
    assert_eq!(json["versions"].as_array().expect("versions").len(), 1);
    assert_eq!(json["active"], 1);
    assert_eq!(notes(track), vec![(60, 0)]);
    assert!(!core.delete_track_version(track, 1));
    // Reject invalid ids.
    assert!(!core.recall_track_version(0, 1));
    assert!(core.capture_track_version(track, "").is_some());
    assert_eq!(core.capture_track_version(0, "x"), None);
}
