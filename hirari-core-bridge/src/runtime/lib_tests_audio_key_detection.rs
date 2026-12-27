fn write_chroma_test_wav(path: &std::path::Path, sample_rate: u32, frames: u32, midi_notes: &[u32]) {
    let mut wav = Vec::with_capacity(44 + frames as usize * 4);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + frames * 4).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(frames * 4).to_le_bytes());
    for i in 0..frames {
        let t = f64::from(i) / f64::from(sample_rate);
        let mut value = 0.0f64;
        for &midi in midi_notes {
            let frequency = 440.0 * 2.0f64.powf((midi as f64 - 69.0) / 12.0);
            value += (2.0 * std::f64::consts::PI * frequency * t).sin();
        }
        let sample = (value / midi_notes.len().max(1) as f64 * 0.4) as f32;
        let pcm = (sample.clamp(-1.0, 1.0) * 32_767.0) as i16;
        wav.extend_from_slice(&pcm.to_le_bytes());
        wav.extend_from_slice(&pcm.to_le_bytes());
    }
    std::fs::write(path, &wav).expect("key fixture wav must be writable");
}

#[test]
fn detect_region_key_reads_chroma_and_applies_project_scale() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_audio_track();
    assert_ne!(track, 0);
    let path = std::env::temp_dir().join(format!(
        "hirari-region-key-{}-{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    write_chroma_test_wav(&path, 48_000, 72_000, &[60, 64, 67]);
    assert!(core.add_region(track, path.to_str().unwrap(), 0.0));
    let layout: serde_json::Value =
        serde_json::from_str(&core.get_project_layout_json()).expect("layout json");
    let region_id = layout
        .as_array()
        .and_then(|tracks| {
            tracks
                .iter()
                .find(|candidate| candidate["id"].as_u64() == Some(u64::from(track)))
        })
        .and_then(|track| track["regions"].as_array())
        .and_then(|regions| regions.first())
        .and_then(|region| region["id"].as_u64())
        .expect("region id") as u32;

    let invalid: serde_json::Value =
        serde_json::from_str(&core.detect_region_key_json(0, 0, false)).unwrap();
    assert_eq!(invalid["code"], "invalid_key_detection_request");
    let missing: serde_json::Value =
        serde_json::from_str(&core.detect_region_key_json(track, 999, false)).unwrap();
    assert_eq!(missing["code"], "key_source_unavailable");

    assert!(core.set_tonal_scale(7, 1));
    let detected: serde_json::Value =
        serde_json::from_str(&core.detect_region_key_json(track, region_id, false)).unwrap();
    assert_eq!(detected["ok"], true, "detect must succeed: {detected}");
    assert_eq!(detected["root"], 0);
    assert_eq!(detected["scale_type"], 0);
    assert_eq!(detected["scale"], "major");
    assert_eq!(detected["applied"], false);
    assert!(detected["confidence"].as_f64().unwrap() > 0.5);
    assert_eq!(core.tonal_root(), 7);
    assert_eq!(core.tonal_scale_type(), 1);

    let applied: serde_json::Value =
        serde_json::from_str(&core.detect_region_key_json(track, region_id, true)).unwrap();
    assert_eq!(applied["ok"], true, "apply must succeed: {applied}");
    assert_eq!(applied["applied"], true);
    assert_eq!(core.tonal_root(), 0);
    assert_eq!(core.tonal_scale_type(), 0);
    let _ = std::fs::remove_file(&path);
}
