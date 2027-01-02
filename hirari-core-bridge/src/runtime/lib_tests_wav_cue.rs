fn wav_data_payload(path: &std::path::Path) -> Vec<u8> {
    let bytes = std::fs::read(path).expect("wav must read");
    let mut offset = 12usize;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        if id == b"data" {
            return bytes[offset + 8..offset + 8 + size].to_vec();
        }
        offset += 8 + size + (size % 2);
    }
    panic!("data chunk missing");
}

#[test]
fn wav_cue_markers_embed_replaces_and_reads_back_ranged_markers() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(44_100, 512));
    assert!(core.upsert_marker_with_end_beat(1, "Intro", 0.0, "#646496", Some(2.0)));
    assert!(core.upsert_marker_with_end_beat(2, "Main", 2.0, "#646496", Some(4.0)));
    let root = std::env::temp_dir().join(format!(
        "hirari-wav-cue-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos())
    ));
    std::fs::create_dir_all(&root).expect("temp dir");
    let wav = root.join("master.wav");
    let frames = 88_200usize;
    let samples: Vec<f32> = (0..frames * 2)
        .map(|index| ((index % 97) as f32 / 97.0 - 0.5) * 0.25)
        .collect();
    assert!(crate::export::write_wav_pcm16(&wav, &samples, 44_100, 2).is_ok());
    let original_data = wav_data_payload(&wav);
    let original_len = std::fs::metadata(&wav).expect("metadata").len();
    let response: serde_json::Value =
        serde_json::from_str(&core.embed_wav_cue_markers_json(wav.to_str().unwrap()))
            .expect("embed JSON");
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["operation"], "embed_wav_cue_markers");
    assert_eq!(response["markers"], 2);
    assert!(response["bytes"].as_u64().unwrap_or(0) > original_len);
    assert_eq!(wav_data_payload(&wav), original_data);
    let read: serde_json::Value =
        serde_json::from_str(&core.wav_cue_markers_json(wav.to_str().unwrap()))
            .expect("read JSON");
    assert_eq!(read["ok"], true, "{read}");
    let markers = read["markers"].as_array().expect("markers");
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[0]["id"], 1);
    assert_eq!(markers[0]["label"], "Intro");
    assert_eq!(markers[0]["sample_offset"], 0);
    assert_eq!(markers[1]["id"], 2);
    assert_eq!(markers[1]["label"], "Main");
    // Two beats at 120 BPM and 44.1 kHz = 44100 frames.
    assert_eq!(markers[1]["sample_offset"], 44_100);
    // Re-embedding replaces the old cue/adtl chunks instead of duplicating.
    let again: serde_json::Value =
        serde_json::from_str(&core.embed_wav_cue_markers_json(wav.to_str().unwrap()))
            .expect("re-embed JSON");
    assert_eq!(again["ok"], true, "{again}");
    let read_again: serde_json::Value =
        serde_json::from_str(&core.wav_cue_markers_json(wav.to_str().unwrap()))
            .expect("read again JSON");
    assert_eq!(read_again["markers"].as_array().map(Vec::len), Some(2));
    assert_eq!(wav_data_payload(&wav), original_data);

    let plain = root.join("plain.wav");
    assert!(crate::export::write_wav_pcm16(&plain, &samples, 44_100, 2).is_ok());
    let plain_read: serde_json::Value =
        serde_json::from_str(&core.wav_cue_markers_json(plain.to_str().unwrap()))
            .expect("plain read JSON");
    assert_eq!(plain_read["ok"], true);
    assert_eq!(plain_read["markers"].as_array().map(Vec::len), Some(0));

    let invalid_path: serde_json::Value =
        serde_json::from_str(&core.embed_wav_cue_markers_json(" ")).expect("invalid path JSON");
    assert_eq!(invalid_path["code"], "invalid_path");
    let empty_core = crate::HirariCore::new_offline().expect("offline core");
    assert!(empty_core.apply_audio_config(44_100, 512));
    let no_markers: serde_json::Value =
        serde_json::from_str(&empty_core.embed_wav_cue_markers_json(plain.to_str().unwrap()))
            .expect("no markers JSON");
    assert_eq!(no_markers["code"], "no_ranged_markers");
    let bogus = root.join("bogus.wav");
    std::fs::write(&bogus, b"not a wave").expect("bogus write");
    let invalid_wav: serde_json::Value =
        serde_json::from_str(&core.embed_wav_cue_markers_json(bogus.to_str().unwrap()))
            .expect("invalid wav JSON");
    assert_eq!(invalid_wav["code"], "invalid_wav");
    let far_core = crate::HirariCore::new_offline().expect("offline core");
    assert!(far_core.apply_audio_config(44_100, 512));
    assert!(far_core.upsert_marker_with_end_beat(1, "Far", 800.0, "#646496", Some(804.0)));
    let far: serde_json::Value =
        serde_json::from_str(&far_core.embed_wav_cue_markers_json(plain.to_str().unwrap()))
            .expect("far JSON");
    assert_eq!(far["code"], "invalid_marker_position");
    let _ = std::fs::remove_dir_all(&root);
}
