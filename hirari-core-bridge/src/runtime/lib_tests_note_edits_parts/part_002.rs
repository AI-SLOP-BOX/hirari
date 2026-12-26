

#[test]
fn processing_history_survives_the_v2_document_round_trip() {
    // The v2 save builds its document from the layout JSON. The engine's own
    // binary format carries the history, so this exercises the other path,
    // where the field used to be dropped between the JSON and the document.
    let unique = unique_tag();
    let wav = std::env::temp_dir().join(format!("{unique}-source.wav"));
    std::fs::write(&wav, b"media-present-for-save-admission").unwrap();
    let wav_path = wav.to_string_lossy().into_owned();
    let layout = serde_json::json!([{
        "id": 1u32,
        "name": "Track 1",
        "type": "Audio",
        "regions": [{
            "id": 7u32,
            "name": "Region",
            "path": wav_path,
            "start": 0u64,
            "len": 48_000u64,
            "source_length": 48_000u64,
            "source_sample_rate": 48_000u32,
            "processing_history": [
                {"id": 3u32, "operation": "gain", "parameter": 0.5, "enabled": true},
                {"id": 4u32, "operation": "normalize", "parameter": -1.25, "enabled": false},
            ],
        }],
    }])
    .to_string();

    let document = crate::project::ProjectDocument::from_layout_json(
        "Round Trip",
        120.0,
        48_000.0,
        &layout,
    )
    .expect("layout must hydrate");
    let region = document
        .regions
        .iter()
        .find(|region| region.id == 7)
        .expect("region 7 must be present");

    assert_eq!(
        region.processing_history.len(),
        2,
        "the layout JSON must carry the processing history into the document"
    );
    assert_eq!(region.processing_history[0].operation, "gain");
    assert_eq!(region.processing_history[1].operation, "normalize");
    assert!(!region.processing_history[1].enabled);

    let path = std::env::temp_dir().join(format!("{unique}-v2.hirari"));
    document
        .save_atomic(path.to_str().unwrap())
        .expect("document must save");
    let reloaded = crate::project::ProjectDocument::load(path.to_str().unwrap())
        .expect("document must load");
    let reloaded_region = reloaded
        .regions
        .iter()
        .find(|region| region.id == 7)
        .expect("region 7 must survive the round trip");
    assert_eq!(
        reloaded_region.processing_history, region.processing_history,
        "the processing history must survive save and load"
    );
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(wav);
}

#[test]
fn archive_manifest_rejects_an_unbounded_total() {
    use crate::project_archive::{ArchiveEntry, ArchiveManifest, ARCHIVE_SCHEMA_VERSION};

    fn entry(index: usize, bytes: u64) -> ArchiveEntry {
        ArchiveEntry {
            source: format!("source{index}.wav"),
            package_path: format!("Media/source{index}.wav"),
            bytes,
            sha256: "a".repeat(64),
            exists: true,
        }
    }

    // Each entry is inside the per-file ceiling, so only the total can catch it.
    let many: Vec<ArchiveEntry> = (0..10)
        .map(|index| entry(index, 2 * 1024 * 1024 * 1024 - index as u64))
        .collect();
    let total: u64 = many.iter().map(|entry| entry.bytes).sum();
    assert!(total > 16 * 1024 * 1024 * 1024, "test must exceed the ceiling");

    let manifest = ArchiveManifest {
        schema_version: ARCHIVE_SCHEMA_VERSION,
        project_file: "project.hirari".into(),
        entries: many,
        missing: Vec::new(),
        total_bytes: total,
    };
    assert!(
        !manifest.validate(),
        "a 20 GiB total must not validate even when every entry is legal"
    );

    // A total just inside the ceiling still validates.
    let small: Vec<ArchiveEntry> = (0..4).map(|index| entry(index, 1024)).collect();
    let small_total: u64 = small.iter().map(|entry| entry.bytes).sum();
    let manifest = ArchiveManifest {
        schema_version: ARCHIVE_SCHEMA_VERSION,
        project_file: "project.hirari".into(),
        entries: small,
        missing: Vec::new(),
        total_bytes: small_total,
    };
    assert!(manifest.validate(), "a bounded total must still validate");
}
