#[test]
fn ddp_manifest_export_maps_ranged_markers_to_cd_sectors() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(44_100, 512));
    assert!(core.upsert_marker_with_end_beat(1, "Intro", 0.0, "#646496", Some(4.0)));
    assert!(core.upsert_marker_with_end_beat(2, "Main", 4.0, "#646496", Some(8.0)));
    let dir = std::env::temp_dir().join(format!(
        "hirari-ddp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("master.ddp-manifest.json");
    let response: serde_json::Value = serde_json::from_str(&core.export_ddp_manifest_json(
        path.to_str().unwrap(),
        "Album One",
        "CAT-001",
        "Hirari Artist",
    ))
    .expect("ddp JSON");
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["tracks"], 2);
    assert_eq!(response["total_sectors"], 300);
    let json = std::fs::read_to_string(&path).expect("manifest file");
    let manifest = crate::delivery::DdpImageManifest::from_json(&json).expect("valid manifest");
    assert_eq!(manifest.album_title, "Album One");
    assert_eq!(manifest.catalog_number, "CAT-001");
    assert_eq!(manifest.tracks.len(), 2);
    assert_eq!(manifest.tracks[0].number, 1);
    assert_eq!(manifest.tracks[0].title, "Intro");
    assert_eq!(manifest.tracks[0].start_sector, 0);
    assert_eq!(manifest.tracks[0].length_sectors, 150);
    assert_eq!(manifest.tracks[1].number, 2);
    assert_eq!(manifest.tracks[1].title, "Main");
    assert_eq!(manifest.tracks[1].start_sector, 150);
    assert_eq!(manifest.tracks[1].length_sectors, 150);

    let bad_title: serde_json::Value = serde_json::from_str(&core.export_ddp_manifest_json(
        path.to_str().unwrap(),
        "",
        "CAT",
        "Artist",
    ))
    .expect("bad title JSON");
    assert_eq!(bad_title["code"], "invalid_ddp_manifest");
    let _ = std::fs::remove_dir_all(&dir);

    let non_cd = crate::HirariCore::new_offline().expect("offline core");
    assert!(non_cd.apply_audio_config(48_000, 512));
    assert!(non_cd.upsert_marker_with_end_beat(1, "Intro", 0.0, "#646496", Some(4.0)));
    let wrong_rate: serde_json::Value = serde_json::from_str(&non_cd.export_ddp_manifest_json(
        "/tmp/hirari-48k.ddp-manifest.json",
        "Album",
        "CAT",
        "Artist",
    ))
    .expect("wrong rate JSON");
    assert_eq!(wrong_rate["code"], "cd_sample_rate_required");
}
