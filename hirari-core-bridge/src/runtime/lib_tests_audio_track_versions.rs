#[test]
fn audio_track_versions_capture_recall_undo_and_isolation() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(48_000, 512));
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let directory = std::env::temp_dir().join(format!(
        "hirari-audio-track-versions-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).expect("temp dir");
    let wav_a = directory.join("a.wav");
    let wav_b = directory.join("b.wav");
    let samples_a: Vec<f32> = (0..1_200).flat_map(|_| [0.1f32, 0.1f32]).collect();
    let samples_b: Vec<f32> = (0..1_200).flat_map(|_| [0.2f32, 0.2f32]).collect();
    assert!(crate::export::write_wav_pcm16(&wav_a, &samples_a, 48_000, 2).is_ok());
    assert!(crate::export::write_wav_pcm16(&wav_b, &samples_b, 48_000, 2).is_ok());
    let track = core.add_audio_track();
    let other = core.add_audio_track();
    assert_ne!(track, 0);
    assert_ne!(other, 0);
    assert!(core.add_region(track, &wav_a.to_string_lossy(), 0.0));
    assert!(core.add_region(other, &wav_a.to_string_lossy(), 0.0));
    let track_regions = |core: &crate::HirariCore, track_id: u32| -> Vec<serde_json::Value> {
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        layout
            .as_array()
            .and_then(|tracks| {
                tracks
                    .iter()
                    .find(|entry| entry["id"].as_u64() == Some(u64::from(track_id)))
            })
            .and_then(|entry| entry["regions"].as_array().cloned())
            .unwrap_or_default()
    };
    let region_id = track_regions(&core, track)[0]["id"]
        .as_u64()
        .expect("region id") as u32;
    assert!(core.set_region_name(track, region_id, "Take A"));
    assert!(core.set_region_gain(track, region_id, 0.5));
    let baseline: serde_json::Value =
        serde_json::from_str(&core.audio_track_versions_json(track)).expect("versions JSON");
    assert_eq!(baseline["ok"], true);
    assert_eq!(baseline["versions"][0]["name"], "Version 1");
    assert_eq!(baseline["versions"][0]["region_count"], 1);
    assert_eq!(baseline["active"], 1);

    assert!(core.add_region(track, &wav_b.to_string_lossy(), 0.0));
    let version_two = core
        .capture_audio_track_version(track, "Two Clips")
        .expect("capture version 2");
    assert_eq!(version_two, 2);
    let edited: serde_json::Value =
        serde_json::from_str(&core.audio_track_versions_json(track)).expect("versions JSON");
    assert_eq!(edited["versions"][1]["region_count"], 2);
    assert_eq!(edited["active"], 2);

    assert!(core.recall_audio_track_version(track, 1));
    let restored = track_regions(&core, track);
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0]["name"], "Take A");
    assert!((restored[0]["clip_gain"].as_f64().unwrap() - 0.5).abs() < 1.0e-5);
    assert_eq!(track_regions(&core, other).len(), 1, "other track untouched");

    // One undo restores the two-region layout from before the recall.
    core.undo();
    assert_eq!(track_regions(&core, track).len(), 2, "undo restores previous regions");

    assert!(core.recall_audio_track_version(track, version_two));
    assert_eq!(track_regions(&core, track).len(), 2);
    assert!(core.rename_audio_track_version(track, version_two, "Edited"));
    let renamed: serde_json::Value =
        serde_json::from_str(&core.audio_track_versions_json(track)).expect("versions JSON");
    assert_eq!(renamed["versions"][1]["name"], "Edited");
    assert!(core.delete_audio_track_version(track, version_two));
    let deleted: serde_json::Value =
        serde_json::from_str(&core.audio_track_versions_json(track)).expect("versions JSON");
    assert_eq!(deleted["versions"].as_array().expect("versions").len(), 1);
    assert_eq!(deleted["active"], 1);
    assert_eq!(track_regions(&core, track).len(), 1);

    let midi = core.add_midi_track();
    let midi_versions: serde_json::Value =
        serde_json::from_str(&core.audio_track_versions_json(midi)).expect("MIDI versions JSON");
    assert_eq!(midi_versions["ok"], false);
    assert_eq!(midi_versions["code"], "not_an_audio_track");
    assert_eq!(core.capture_audio_track_version(midi, "Nope"), None);

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn audio_track_versions_persist_through_project_save_and_load() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(48_000, 512));
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let directory = std::env::temp_dir().join(format!(
        "hirari-audio-versions-persist-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).expect("temp dir");
    let wav_a = directory.join("a.wav");
    let wav_b = directory.join("b.wav");
    let samples_a: Vec<f32> = (0..1_200).flat_map(|_| [0.1f32, 0.1f32]).collect();
    let samples_b: Vec<f32> = (0..1_200).flat_map(|_| [0.2f32, 0.2f32]).collect();
    assert!(crate::export::write_wav_pcm16(&wav_a, &samples_a, 48_000, 2).is_ok());
    assert!(crate::export::write_wav_pcm16(&wav_b, &samples_b, 48_000, 2).is_ok());
    let track = core.add_audio_track();
    assert_ne!(track, 0);
    assert!(core.add_region(track, &wav_a.to_string_lossy(), 0.0));
    let layout: serde_json::Value =
        serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
    let region_id = layout
        .as_array()
        .and_then(|tracks| {
            tracks
                .iter()
                .find(|entry| entry["id"].as_u64() == Some(u64::from(track)))
        })
        .and_then(|entry| entry["regions"].as_array())
        .and_then(|regions| regions.first())
        .and_then(|region| region["id"].as_u64())
        .expect("region id") as u32;
    assert!(core.set_region_name(track, region_id, "Take A"));
    assert!(core.set_region_gain(track, region_id, 0.5));
    let _: serde_json::Value =
        serde_json::from_str(&core.audio_track_versions_json(track)).expect("baseline JSON");
    assert!(core.add_region(track, &wav_b.to_string_lossy(), 0.0));
    let version_two = core
        .capture_audio_track_version(track, "Two Clips")
        .expect("capture version 2");
    assert_eq!(version_two, 2);

    let path = directory.join("versions.hirari");
    let path_text = path.to_str().expect("temp project path");
    assert!(core.save_project(path_text));
    let reloaded = crate::HirariCore::new().expect("core must initialize");
    assert!(reloaded.load_project(path_text));
    let reloaded_layout: serde_json::Value =
        serde_json::from_str(&reloaded.get_project_layout_json()).expect("layout JSON");
    let audio_track = reloaded_layout
        .as_array()
        .and_then(|tracks| {
            tracks.iter().find(|track| {
                track.get("type").and_then(serde_json::Value::as_str) == Some("Audio")
            })
        })
        .and_then(|track| track.get("id"))
        .and_then(serde_json::Value::as_u64)
        .expect("audio track id") as u32;
    let listed: serde_json::Value =
        serde_json::from_str(&reloaded.audio_track_versions_json(audio_track))
            .expect("reloaded versions JSON");
    assert_eq!(listed["ok"], true);
    let versions = listed["versions"].as_array().expect("versions");
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0]["name"], "Version 1");
    assert_eq!(versions[1]["name"], "Two Clips");
    assert_eq!(versions[1]["region_count"], 2);
    assert_eq!(listed["active"], 2);

    assert!(reloaded.recall_audio_track_version(audio_track, 1));
    let restored_layout: serde_json::Value =
        serde_json::from_str(&reloaded.get_project_layout_json()).expect("layout JSON");
    let regions = restored_layout
        .as_array()
        .and_then(|tracks| {
            tracks
                .iter()
                .find(|entry| entry["id"].as_u64() == Some(u64::from(audio_track)))
        })
        .and_then(|entry| entry["regions"].as_array().cloned())
        .unwrap_or_default();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0]["name"], "Take A");
    assert!((regions[0]["clip_gain"].as_f64().unwrap() - 0.5).abs() < 1.0e-5);

    reloaded.new_project();
    let fresh_track = reloaded.add_audio_track();
    let fresh: serde_json::Value =
        serde_json::from_str(&reloaded.audio_track_versions_json(fresh_track))
            .expect("fresh versions JSON");
    assert_eq!(fresh["versions"].as_array().expect("versions").len(), 1);
    assert_eq!(fresh["versions"][0]["name"], "Version 1");
    let _ = std::fs::remove_dir_all(&directory);
}
