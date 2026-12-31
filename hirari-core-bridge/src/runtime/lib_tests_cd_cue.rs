#[test]
fn cd_cue_sheet_encodes_ranged_markers_as_tracks() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(44_100, 512));
    assert!(core.upsert_marker_with_end_beat(1, "Intro", 0.0, "#646496", Some(4.0)));
    assert!(core.upsert_marker_with_end_beat(2, "Main \"Mix\"", 4.0, "#646496", Some(8.0)));
    let dir = std::env::temp_dir().join(format!(
        "hirari-cue-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let cue_path = dir.join("master.cue");
    let response: serde_json::Value = serde_json::from_str(
        &core.export_cd_cue_sheet_json(cue_path.to_str().unwrap(), "mix.wav"),
    )
    .expect("cue JSON");
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["tracks"], 2);
    let text = std::fs::read_to_string(&cue_path).expect("cue file");
    assert!(text.starts_with("FILE \"mix.wav\" WAVE\n"));
    assert!(text.contains("  TRACK 01 AUDIO\n    TITLE \"Intro\"\n    INDEX 01 00:00:00\n"));
    assert!(text.contains("  TRACK 02 AUDIO\n    TITLE \"Main 'Mix'\"\n    INDEX 01 00:02:00\n"));

    let invalid_name: serde_json::Value = serde_json::from_str(
        &core.export_cd_cue_sheet_json(cue_path.to_str().unwrap(), "bad\"name.wav"),
    )
    .expect("invalid name JSON");
    assert_eq!(invalid_name["code"], "invalid_audio_filename");
    let _ = std::fs::remove_dir_all(&dir);

    let empty_core = crate::HirariCore::new_offline().expect("offline core");
    let no_ranges: serde_json::Value = serde_json::from_str(
        &empty_core.export_cd_cue_sheet_json("/tmp/hirari-empty.cue", "mix.wav"),
    )
    .expect("no ranges JSON");
    assert_eq!(no_ranges["code"], "no_ranged_markers");
    let bad_path: serde_json::Value =
        serde_json::from_str(&core.export_cd_cue_sheet_json("", "mix.wav"))
            .expect("bad path JSON");
    assert_eq!(bad_path["code"], "invalid_path");
}
