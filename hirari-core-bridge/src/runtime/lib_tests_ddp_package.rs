fn write_ddp_test_wav(path: &std::path::Path, frames: u32, channels: u16) {
    let sample_rate = 44_100u32;
    let bytes_per_frame = 2 * channels;
    let data_len = frames * u32::from(bytes_per_frame);
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * u32::from(bytes_per_frame)).to_le_bytes());
    wav.extend_from_slice(&bytes_per_frame.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for frame in 0..frames {
        let sample = ((frame % 64) as i16 * 100) as i16;
        for _ in 0..channels {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
    }
    std::fs::write(path, wav).expect("test wav must write");
}

#[test]
fn ddp_delivery_package_writes_manifest_cue_image_and_master() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(44_100, 512));
    assert!(core.upsert_marker_with_end_beat(1, "Intro", 0.0, "#646496", Some(4.0)));
    assert!(core.upsert_marker_with_end_beat(2, "Main", 4.0, "#646496", Some(8.0)));
    let root = std::env::temp_dir().join(format!(
        "hirari-ddp-package-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos())
    ));
    std::fs::create_dir_all(&root).expect("temp dir");
    let wav = root.join("source.wav");
    // 2 s at 44.1 kHz = 88200 frames = 352800 bytes = 150 CD sectors.
    write_ddp_test_wav(&wav, 88_200, 2);
    let source_bytes = std::fs::read(&wav).expect("source wav");
    let package = root.join("delivery");
    let response: serde_json::Value = serde_json::from_str(&core.export_ddp_package_json(
        package.to_str().unwrap(),
        wav.to_str().unwrap(),
        "Album One",
        "CAT-001",
        "Hirari Artist",
    ))
    .expect("package JSON");
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["operation"], "export_ddp_package");
    assert_eq!(response["tracks"], 2);
    assert_eq!(response["sectors"], 150);
    assert_eq!(response["bytes"], 352_800);
    assert_eq!(
        response["master_bytes"].as_u64(),
        Some(source_bytes.len() as u64)
    );
    assert!(response["manifest_bytes"].as_u64().unwrap_or(0) > 0);
    assert!(response["cue_bytes"].as_u64().unwrap_or(0) > 0);
    let manifest_json =
        std::fs::read_to_string(package.join("manifest.json")).expect("manifest file");
    let manifest =
        crate::delivery::DdpImageManifest::from_json(&manifest_json).expect("valid manifest");
    assert_eq!(manifest.tracks.len(), 2);
    assert_eq!(manifest.tracks[0].start_sector, 0);
    assert_eq!(manifest.tracks[0].length_sectors, 150);
    assert_eq!(manifest.tracks[1].start_sector, 150);
    assert_eq!(manifest.tracks[1].length_sectors, 150);
    let cue = std::fs::read_to_string(package.join("tracks.cue")).expect("cue file");
    assert!(cue.contains("FILE \"master.wav\" WAVE"), "{cue}");
    assert!(cue.contains("TRACK 01 AUDIO"), "{cue}");
    assert!(cue.contains("INDEX 01 00:00:00"), "{cue}");
    assert!(cue.contains("INDEX 01 00:02:00"), "{cue}");
    let image = std::fs::read(package.join("image.bin")).expect("raw image");
    assert_eq!(image.len(), 352_800);
    assert_eq!(
        &image[..16],
        &source_bytes[44..60],
        "raw image must copy PCM data verbatim"
    );
    let master = std::fs::read(package.join("master.wav")).expect("master copy");
    assert_eq!(master, source_bytes);

    let invalid_path: serde_json::Value =
        serde_json::from_str(&core.export_ddp_package_json("", wav.to_str().unwrap(), "A", "", "P"))
            .expect("invalid path JSON");
    assert_eq!(invalid_path["code"], "invalid_path");
    let non_cd = crate::HirariCore::new_offline().expect("offline core");
    assert!(non_cd.apply_audio_config(48_000, 512));
    assert!(non_cd.upsert_marker_with_end_beat(1, "Intro", 0.0, "#646496", Some(4.0)));
    let wrong_rate: serde_json::Value = serde_json::from_str(&non_cd.export_ddp_package_json(
        package.to_str().unwrap(),
        wav.to_str().unwrap(),
        "Album",
        "CAT",
        "Artist",
    ))
    .expect("wrong rate JSON");
    assert_eq!(wrong_rate["code"], "cd_sample_rate_required");
    let empty_core = crate::HirariCore::new_offline().expect("offline core");
    assert!(empty_core.apply_audio_config(44_100, 512));
    let no_ranges: serde_json::Value = serde_json::from_str(&empty_core.export_ddp_package_json(
        package.to_str().unwrap(),
        wav.to_str().unwrap(),
        "Album",
        "CAT",
        "Artist",
    ))
    .expect("no ranges JSON");
    assert_eq!(no_ranges["code"], "no_ranged_markers");
    let bogus_wav = root.join("bogus.wav");
    std::fs::write(&bogus_wav, b"not a wave file").expect("bogus wav");
    let invalid_wav: serde_json::Value = serde_json::from_str(&core.export_ddp_package_json(
        package.to_str().unwrap(),
        bogus_wav.to_str().unwrap(),
        "Album",
        "CAT",
        "Artist",
    ))
    .expect("invalid wav JSON");
    assert_eq!(invalid_wav["code"], "invalid_wav");
    let mono_wav = root.join("mono.wav");
    write_ddp_test_wav(&mono_wav, 88_200, 1);
    let invalid_format: serde_json::Value = serde_json::from_str(&core.export_ddp_package_json(
        package.to_str().unwrap(),
        mono_wav.to_str().unwrap(),
        "Album",
        "CAT",
        "Artist",
    ))
    .expect("invalid format JSON");
    assert_eq!(invalid_format["code"], "invalid_cd_format");
    let _ = std::fs::remove_dir_all(&root);
}
