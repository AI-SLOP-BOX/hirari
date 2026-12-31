fn bwf_wav_fixture(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hirari-bwf-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("master.wav");
    let samples: Vec<f32> = (0..480)
        .flat_map(|frame| {
            let value = (frame as f32 * 0.01).sin() * 0.25;
            [value, -value]
        })
        .collect();
    crate::export::write_wav_pcm16(&path, &samples, 48_000, 2).expect("wav fixture");
    path
}

fn wav_data_chunk(bytes: &[u8]) -> Vec<u8> {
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

fn wav_chunk_payload<'a>(bytes: &'a [u8], id: &[u8; 4]) -> Option<&'a [u8]> {
    let mut offset = 12usize;
    while offset + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        if &bytes[offset..offset + 4] == id {
            return Some(&bytes[offset + 8..offset + 8 + size]);
        }
        offset += 8 + size + (size % 2);
    }
    None
}

#[test]
fn broadcast_wave_metadata_embeds_bext_and_ixml_without_touching_audio() {
    let path = bwf_wav_fixture("embed");
    let before = std::fs::read(&path).expect("original wav");
    let audio_before = wav_data_chunk(&before);
    let payload = serde_json::json!({
        "bext": {
            "description": "Final broadcast master",
            "originator": "Hirari",
            "originator_reference": "JP-HIRARI-20261231-001",
            "origination_date": "2026-12-31",
            "origination_time": "21:15:00",
            "time_reference_samples": (2_u64 << 32) | 7,
            "coding_history": "A=PCM,F=48000,W=24,M=stereo",
        },
        "ixml": {
            "project": "Film <Mix>",
            "author": "Mixer & Co",
            "frame_rate": 23.976,
            "tempo_bpm": 120.0,
            "channel_roles": ["Left", "Right"],
        }
    });
    let response: serde_json::Value = serde_json::from_str(
        &crate::HirariCore::new_offline()
            .expect("core")
            .embed_wav_broadcast_metadata_json(path.to_str().unwrap(), &payload.to_string()),
    )
    .expect("embed JSON");
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["bext"], true);
    assert_eq!(response["ixml"], true);
    let bytes = std::fs::read(&path).expect("embedded wav");
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(
        u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize,
        bytes.len() - 8
    );
    assert_eq!(&bytes[12..16], b"bext");
    let bext = wav_chunk_payload(&bytes, b"bext").expect("bext chunk");
    assert_eq!(&bext[0..24], b"Final broadcast master\0\0");
    assert_eq!(&bext[256..262], b"Hirari");
    assert_eq!(&bext[320..330], b"2026-12-31");
    assert_eq!(&bext[330..338], b"21:15:00");
    assert_eq!(u32::from_le_bytes(bext[338..342].try_into().unwrap()), 7);
    assert_eq!(u32::from_le_bytes(bext[342..346].try_into().unwrap()), 2);
    assert_eq!(u16::from_le_bytes(bext[346..348].try_into().unwrap()), 2);
    assert_eq!(&bext[602..], b"A=PCM,F=48000,W=24,M=stereo");
    let ixml = String::from_utf8(wav_chunk_payload(&bytes, b"iXML").expect("iXML").to_vec())
        .expect("iXML utf8");
    assert!(ixml.contains("<PROJECT>Film &lt;Mix&gt;</PROJECT>"));
    assert!(ixml.contains("<NOTE>Mixer &amp; Co</NOTE>"));
    assert!(ixml.contains("<TIMECODE_RATE>23.976</TIMECODE_RATE>"));
    assert!(ixml.contains("<TEMPO>120.000</TEMPO>"));
    assert!(ixml.contains("<FUNCTION>L</FUNCTION>"));
    assert!(ixml.contains("<FUNCTION>R</FUNCTION>"));
    assert_eq!(wav_data_chunk(&bytes), audio_before, "audio bytes must be unchanged");

    // Embedding again replaces the chunks instead of duplicating them.
    let response: serde_json::Value = serde_json::from_str(
        &crate::HirariCore::new_offline()
            .expect("core")
            .embed_wav_broadcast_metadata_json(
                path.to_str().unwrap(),
                &serde_json::json!({"bext": payload["bext"]}).to_string(),
            ),
    )
    .expect("re-embed JSON");
    assert_eq!(response["ok"], true, "{response}");
    let bytes = std::fs::read(&path).expect("re-embedded wav");
    assert!(wav_chunk_payload(&bytes, b"bext").is_some());
    assert!(wav_chunk_payload(&bytes, b"iXML").is_none());
    assert_eq!(wav_data_chunk(&bytes), audio_before);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn broadcast_wave_metadata_refuses_invalid_payloads_and_non_wav_files() {
    let path = bwf_wav_fixture("invalid");
    let before = std::fs::read(&path).expect("original wav");
    let core = crate::HirariCore::new_offline().expect("core");
    let bad_date = serde_json::json!({
        "bext": {
            "description": "Master",
            "originator": "Hirari",
            "originator_reference": "ref",
            "origination_date": "2025-02-29",
            "origination_time": "00:00:00",
            "time_reference_samples": 0,
            "coding_history": "",
        }
    });
    let response: serde_json::Value =
        serde_json::from_str(&core.embed_wav_broadcast_metadata_json(
            path.to_str().unwrap(),
            &bad_date.to_string(),
        ))
        .expect("invalid JSON");
    assert_eq!(response["ok"], false);
    assert_eq!(response["code"], "invalid_broadcast_metadata");
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let empty: serde_json::Value = serde_json::from_str(
        &core.embed_wav_broadcast_metadata_json(path.to_str().unwrap(), "{}"),
    )
    .expect("empty JSON");
    assert_eq!(empty["code"], "invalid_broadcast_metadata");
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let bad_wav = path.parent().unwrap().join("not.wav");
    std::fs::write(&bad_wav, b"not a wave file").unwrap();
    let valid = serde_json::json!({
        "bext": {
            "description": "Master",
            "originator": "Hirari",
            "originator_reference": "ref",
            "origination_date": "2026-12-31",
            "origination_time": "00:00:00",
            "time_reference_samples": 0,
            "coding_history": "",
        }
    });
    let response: serde_json::Value = serde_json::from_str(
        &core.embed_wav_broadcast_metadata_json(
            bad_wav.to_str().unwrap(),
            &valid.to_string(),
        ),
    )
    .expect("non-wav JSON");
    assert_eq!(response["ok"], false);
    assert_eq!(response["code"], "invalid_wav");
    let missing: serde_json::Value = serde_json::from_str(
        &core.embed_wav_broadcast_metadata_json(
            path.parent().unwrap().join("missing.wav").to_str().unwrap(),
            &valid.to_string(),
        ),
    )
    .expect("missing JSON");
    assert_eq!(missing["code"], "io_failed");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
