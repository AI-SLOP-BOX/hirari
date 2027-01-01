#[test]
fn cd_raw_image_writes_2352_byte_sectors_from_a_red_book_wav() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let dir = std::env::temp_dir().join(format!(
        "hirari-cd-image-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let wav = dir.join("master.wav");
    let frames = 1_200usize;
    let samples: Vec<f32> = (0..frames)
        .flat_map(|frame| {
            let value = (frame as f32 * 0.01).sin() * 0.25;
            [value, -value]
        })
        .collect();
    crate::export::write_wav_pcm16(&wav, &samples, 44_100, 2).expect("wav fixture");
    let image = dir.join("master.bin");
    let response: serde_json::Value = serde_json::from_str(
        &core.export_cd_raw_image_json(wav.to_str().unwrap(), image.to_str().unwrap()),
    )
    .expect("cd image JSON");
    assert_eq!(response["ok"], true, "{response}");
    // 1,200 stereo 16-bit frames = 4,800 bytes; 3 sectors = 7,056 bytes.
    assert_eq!(response["sectors"], 3);
    assert_eq!(response["bytes"], 7_056);
    let bytes = std::fs::read(&image).expect("image file");
    assert_eq!(bytes.len(), 7_056);
    let wav_bytes = std::fs::read(&wav).expect("wav bytes");
    assert_eq!(&bytes[..4_800], &wav_bytes[44..4_844]);
    assert!(bytes[4_800..].iter().all(|byte| *byte == 0));

    let wrong_rate = dir.join("wrong.wav");
    crate::export::write_wav_pcm16(&wrong_rate, &samples, 48_000, 2).expect("48k wav");
    let response: serde_json::Value = serde_json::from_str(
        &core.export_cd_raw_image_json(
            wrong_rate.to_str().unwrap(),
            dir.join("wrong.bin").to_str().unwrap(),
        ),
    )
    .expect("wrong rate JSON");
    assert_eq!(response["code"], "invalid_cd_format");
    let missing: serde_json::Value = serde_json::from_str(&core.export_cd_raw_image_json(
        dir.join("missing.wav").to_str().unwrap(),
        image.to_str().unwrap(),
    ))
    .expect("missing JSON");
    assert_eq!(missing["code"], "io_failed");
    let invalid_path: serde_json::Value =
        serde_json::from_str(&core.export_cd_raw_image_json("", "x.bin")).expect("invalid JSON");
    assert_eq!(invalid_path["code"], "invalid_path");
    let _ = std::fs::remove_dir_all(&dir);
}
