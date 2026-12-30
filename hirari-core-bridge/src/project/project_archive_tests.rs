//! Tests split out of project_archive.rs.

use super::*;
use crate::persistence::ProjectMetadata;
use crate::project::{ProjectDocument, ProjectRegion};

fn project(path: &str) -> ProjectDocument {
    ProjectDocument {
        schema_version: 1,
        contract_version: 1,
        project_id: "p".into(),
        metadata: ProjectMetadata::default(),
        sample_rate: 48_000.0,
        master_gain: 1.0,
        cycle_start_sample: 0,
        cycle_end_sample: 0,
        cycle_enabled: false,
        punch_start_sample: None,
        punch_end_sample: None,
        punch_enabled: false,
        metronome_enabled: false,
        tracks: vec![],
        aux_track_ids: vec![],
        regions: vec![ProjectRegion {
            id: 1,
            track_id: 1,
            name: "a".into(),
            path: path.into(),
            start: 0,
            length: 1,
            source_length: 1,
            source_sample_rate: 48_000,
            source_offset: 0,
            base_source_offset: 0,
            base_length: 1,
            base_start: Some(0),
            muted: false,
            locked: false,
            clip_gain: 1.0,
            fade_in_samples: 0,
            fade_out_samples: 0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: false,
            pitch_semitones: 0.0,
            reverse: false,
            loop_count: 1,
            sync_group: 0,
            processing_history: Vec::new(),
            range_edits: Vec::new(),
            audio_note_segments: Vec::new(),
        }],
        plugin_instances: vec![],
        midi_learn_mappings: vec![],
        midi_notes: vec![],
        chord_track: vec![],
        midi_events: vec![],
        tempo_events: vec![],
        time_signature_events: vec![],
        macro_mappings: vec![],
        macro_values: vec![],
        warp_markers: vec![],
        render_targets: vec![],
        freeze_artifacts: vec![],
        sidechain_routes: vec![],
        feedback_routes: vec![],
        audio_routes: vec![],
        audio_input_assignments: vec![],
        step_sequencer_patterns: vec![],
        openutau_vocals: vec![],
        comp_takes: vec![],
        comp_segments: vec![],
        track_stacks: vec![],
        track_stack_base_volumes: vec![],
        markers: vec![],
        repeat_sections: Vec::new(),
        drum_lane_names: Vec::new(),
        arranger_sections: Vec::new(),
        groove_templates: Vec::new(),
        hitpoints: Vec::new(),
        clip_controller_events: Vec::new(),
        vca_groups: vec![],
        hardware_inserts: vec![],
        control_room: None,
        mix_snapshots: Vec::new(),
        ara2_document: None,
        key_signature_events: Vec::new(),
        track_versions: Vec::new(),
        audio_track_versions: Vec::new(),
        score_system_breaks: Vec::new(),
        score_page_breaks: Vec::new(),
        score_publication: Default::default(),
        workspace_layouts: Default::default(),
    }
}

#[test]
fn plans_missing_and_existing_dependencies() {
    let root = std::env::temp_dir().join(format!("hirari-archive-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("take.wav"), b"audio").unwrap();
    let manifest = ProjectArchive::plan(root.join("song.hirari"), &project("take.wav")).unwrap();
    assert!(manifest.validate());
    assert_eq!(manifest.entries.len(), 1);
    assert!(manifest.missing.is_empty());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn creates_and_verifies_package() {
    let root = std::env::temp_dir().join(format!("hirari-package-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("take.wav"), b"audio").unwrap();
    let package = root.join("song.hirari-package");
    let manifest = ProjectArchive::create(
        root.join("song.hirari"),
        b"{}",
        &project("take.wav"),
        &package,
    )
    .unwrap();
    assert_eq!(
        ProjectArchive::verify(&package).unwrap(),
        Vec::<String>::new()
    );
    assert!(manifest.validate());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn packages_are_byte_reproducible_with_fixed_entry_timestamps() {
    // The zip writer default stamps entries with the current time, so
    // re-packaging an unchanged project used to produce different
    // bytes every run. Entries now carry a fixed DOS-epoch stamp.
    let root = std::env::temp_dir().join(format!(
        "hirari-package-deterministic-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("take.wav"), b"audio").unwrap();
    let first = root.join("one.hirari-package");
    let second = root.join("two.hirari-package");
    for package in [&first, &second] {
        ProjectArchive::create_single_file(
            root.join("song.hirari"),
            b"{}",
            &project("take.wav"),
            package,
        )
        .unwrap();
    }
    assert_eq!(
        fs::read(&first).unwrap(),
        fs::read(&second).unwrap(),
        "identical content must package byte-identically"
    );
    let mut archive = ReadZipArchive::new(File::open(&first).unwrap()).unwrap();
    for index in 0..archive.len() {
        let entry = archive.by_index(index).unwrap();
        let stamp = entry.last_modified().expect("entries carry a timestamp");
        assert_eq!(
            (
                stamp.year(),
                stamp.month(),
                stamp.day(),
                stamp.hour(),
                stamp.minute(),
                stamp.second()
            ),
            (1980, 1, 1, 0, 0, 0),
            "entry {} must not embed wall-clock time",
            entry.name().unwrap_or_default()
        );
    }
    let _ = fs::remove_dir_all(root);
}

#[test]
fn gives_same_named_dependencies_unique_package_paths() {
    let root =
        std::env::temp_dir().join(format!("hirari-archive-collision-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("one")).unwrap();
    fs::create_dir_all(root.join("two")).unwrap();
    fs::write(root.join("one/take.wav"), b"same audio").unwrap();
    fs::write(root.join("two/take.wav"), b"same audio").unwrap();
    let mut document = project("one/take.wav");
    document.regions.push(ProjectRegion {
        id: 2,
        path: "two/take.wav".into(),
        ..document.regions[0].clone()
    });

    let manifest = ProjectArchive::plan(root.join("song.hirari"), &document).unwrap();

    assert!(manifest.validate());
    assert_eq!(manifest.entries.len(), 2);
    assert_ne!(
        manifest.entries[0].package_path,
        manifest.entries[1].package_path
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn manifest_rejects_traversal_and_duplicate_missing_paths() {
    let mut manifest = ArchiveManifest {
        schema_version: ARCHIVE_SCHEMA_VERSION,
        project_file: "song.hirari".into(),
        entries: vec![ArchiveEntry {
            source: "take.wav".into(),
            package_path: "Media/../take.wav".into(),
            bytes: 1,
            sha256: "0".repeat(64),
            exists: true,
        }],
        missing: vec![],
        total_bytes: 1,
    };
    assert!(!manifest.validate());
    manifest.entries.clear();
    manifest.total_bytes = 0;
    manifest.missing = vec!["lost.wav".into(), "lost.wav".into()];
    assert!(!manifest.validate());
}

#[test]
fn verify_reports_packaged_file_size_changes() {
    let root = std::env::temp_dir().join(format!("hirari-package-tamper-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("take.wav"), b"audio").unwrap();
    let package = root.join("song.hirari-package");
    let manifest = ProjectArchive::create(
        root.join("song.hirari"),
        b"{}",
        &project("take.wav"),
        &package,
    )
    .unwrap();
    fs::write(
        package.join(&manifest.entries[0].package_path),
        b"longer audio",
    )
    .unwrap();

    let errors = ProjectArchive::verify(&package).unwrap();

    assert_eq!(
        errors,
        vec![format!(
            "size mismatch: {}",
            manifest.entries[0].package_path
        )]
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn oversized_manifest_is_rejected_before_allocation() {
    let root =
        std::env::temp_dir().join(format!("hirari-oversized-manifest-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let package = root.join("song.hirari-package");
    fs::create_dir_all(&package).unwrap();
    let file = File::create(package.join("manifest.json")).unwrap();
    file.set_len(MAX_MANIFEST_BYTES + 1).unwrap();

    let result = ProjectArchive::read_manifest(&package);

    assert!(result.is_err());
    let _ = fs::remove_dir_all(root);
}

fn portability_fixture_dir(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hirari-archive-portability-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_tiny_wav(path: &Path, sample: i16, frames: u32) {
    let mut wav = Vec::with_capacity(44 + frames as usize * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&96_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(frames * 2).to_le_bytes());
    for _ in 0..frames {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, &wav).unwrap();
}

fn layout_with_region(region_path: &str) -> String {
    format!(
        r#"[{{"id":7,"name":"Keys","regions":[{{"id":3,"name":"Take","start":0,"len":2048,"path":{}}}]}}]"#,
        serde_json::Value::String(region_path.to_owned())
    )
}

#[test]
fn renamed_project_directory_still_resolves_relative_media() {
    // (a) Native project JSON path: media under the project directory is
    // stored relative at save, so renaming the whole directory keeps
    // every region pointing at its file.
    let root = portability_fixture_dir("renamed");
    let project_dir = root.join("proj-original");
    let wav_path = project_dir.join("audio").join("take.wav");
    write_tiny_wav(&wav_path, 256, 4_800);
    let wav_bytes = fs::read(&wav_path).unwrap();
    let project_path = project_dir.join("session.hirari");
    let document = ProjectDocument::from_layout_json_for_project(
        "Demo",
        120.0,
        48_000.0,
        &layout_with_region(&wav_path.to_string_lossy()),
        &project_path,
    )
    .unwrap();
    assert_eq!(document.regions[0].path, "audio/take.wav");
    document
        .save_atomic(&project_path.to_string_lossy())
        .unwrap();

    let renamed_dir = root.join("proj-renamed");
    fs::rename(&project_dir, &renamed_dir).unwrap();
    let loaded = ProjectDocument::load(&renamed_dir.join("session.hirari").to_string_lossy())
        .expect("renamed project must load as a document");
    assert_eq!(loaded.regions[0].path, "audio/take.wav");
    let resolved =
        crate::project::resolve_media_path(&loaded.regions[0].path, Some(&renamed_dir));
    assert_eq!(fs::read(&resolved).unwrap(), wav_bytes);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn single_file_archive_round_trip_preserves_renamed_relative_media() {
    // (d) The single-file ZIP archive of a relativized project restores
    // to a differently named directory with its media intact, even
    // after the original directory is moved away.
    let root = portability_fixture_dir("zip-roundtrip");
    let project_dir = root.join("proj-original");
    let wav_path = project_dir.join("audio").join("take.wav");
    write_tiny_wav(&wav_path, -256, 4_800);
    let wav_bytes = fs::read(&wav_path).unwrap();
    let project_path = project_dir.join("session.hirari");
    let document = ProjectDocument::from_layout_json_for_project(
        "Demo",
        120.0,
        48_000.0,
        &layout_with_region(&wav_path.to_string_lossy()),
        &project_path,
    )
    .unwrap();
    document
        .save_atomic(&project_path.to_string_lossy())
        .unwrap();
    let project_json = fs::read(&project_path).unwrap();

    let package = root.join("bundle.hirari-package");
    ProjectArchive::create_single_file(&project_path, &project_json, &document, &package)
        .unwrap();
    assert!(ProjectArchive::verify_single_file(&package).unwrap().is_empty());

    let moved_away = root.join("proj-moved-away");
    fs::rename(&project_dir, &moved_away).unwrap();
    let restored_dir = root.join("restored-renamed");
    ProjectArchive::restore_single_file(&package, &restored_dir).unwrap();

    let restored_media = restored_dir.join("Media").join("take.wav");
    assert_eq!(fs::read(&restored_media).unwrap(), wav_bytes);
    assert!(
        !fs::symlink_metadata(&restored_media)
            .unwrap()
            .file_type()
            .is_symlink(),
        "restored media must be a regular file"
    );
    let loaded =
        ProjectDocument::load(&restored_dir.join("project.json").to_string_lossy()).unwrap();
    assert_eq!(loaded.regions[0].path, "Media/take.wav");
    let resolved =
        crate::project::resolve_media_path(&loaded.regions[0].path, Some(&restored_dir));
    assert_eq!(fs::read(&resolved).unwrap(), wav_bytes);

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn archive_packages_a_final_component_symlink_to_a_regular_file() {
    // (b) at the archive seam: a region whose final component is a
    // symlink to a real file elsewhere in the project is packaged by
    // content (the plan follows the link), and the restore holds a
    // regular file with the target's bytes. (Links escaping the
    // project dir are refused by the containment check — see the
    // escape_tests in project_archive_impl.rs.)
    let root = portability_fixture_dir("symlink-media");
    let project_dir = root.join("proj");
    let real_wav = project_dir.join("real.wav");
    write_tiny_wav(&real_wav, 512, 4_800);
    let link = project_dir.join("audio").join("link.wav");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real_wav, &link).unwrap();

    let document = ProjectDocument::from_layout_json(
        "Demo",
        120.0,
        48_000.0,
        &layout_with_region("audio/link.wav"),
    )
    .unwrap();
    let project_json = serde_json::to_vec_pretty(&document).unwrap();
    let package = root.join("symlink.hirari-package");
    let manifest = ProjectArchive::create_single_file(
        project_dir.join("session.hirari"),
        &project_json,
        &document,
        &package,
    )
    .unwrap();
    assert_eq!(manifest.entries.len(), 1);
    assert!(manifest.missing.is_empty());

    let restored_dir = root.join("restored");
    ProjectArchive::restore_single_file(&package, &restored_dir).unwrap();
    let restored_media = restored_dir.join("Media").join("link.wav");
    assert_eq!(fs::read(&restored_media).unwrap(), fs::read(&real_wav).unwrap());
    assert!(
        !fs::symlink_metadata(&restored_media)
            .unwrap()
            .file_type()
            .is_symlink(),
        "archive restore must materialize the link target as a regular file"
    );

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn archive_plan_reports_a_broken_symlink_as_missing_media() {
    // (c) at the archive seam: a broken final-component symlink is
    // missing media named by the plan, and packaging refuses it,
    // instead of blocking or packaging the link itself.
    let root = portability_fixture_dir("broken-symlink");
    let project_dir = root.join("proj");
    let link = project_dir.join("audio").join("broken.wav");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(root.join("external").join("gone.wav"), &link).unwrap();

    let document = ProjectDocument::from_layout_json(
        "Demo",
        120.0,
        48_000.0,
        &layout_with_region("audio/broken.wav"),
    )
    .unwrap();
    let project_file = project_dir.join("session.hirari");
    let (sender, receiver) = std::sync::mpsc::channel();
    let plan_project_file = project_file.clone();
    let plan_document = document.clone();
    std::thread::spawn(move || {
        let _ = sender.send(
            ProjectArchive::plan(&plan_project_file, &plan_document)
                .map(|manifest| manifest.missing)
                .unwrap_or_else(|error| vec![format!("plan error: {error}")] ),
        );
    });
    let missing = receiver
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("archive planning a broken symlink must finish promptly");
    assert_eq!(missing.len(), 1, "broken symlink must be the one missing asset: {missing:?}");
    assert!(
        missing[0].contains("broken.wav"),
        "the missing report must name the asset: {missing:?}"
    );

    let project_json = serde_json::to_vec_pretty(&document).unwrap();
    let error = ProjectArchive::create_single_file(
        &project_file,
        &project_json,
        &document,
        root.join("broken.hirari-package"),
    )
    .expect_err("packaging a broken symlink must refuse");
    assert!(
        error.to_string().contains("missing media"),
        "the refusal must name the missing media: {error}"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn restores_verified_package_atomically() {
    let root = std::env::temp_dir().join(format!("hirari-restore-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("take.wav"), b"audio").unwrap();
    let package = root.join("song.hirari-package");
    ProjectArchive::create(
        root.join("song.hirari"),
        b"{}",
        &project("take.wav"),
        &package,
    )
    .unwrap();
    let destination = root.join("restored");
    let restored = ProjectArchive::restore(&package, &destination).unwrap();
    assert_eq!(restored.len(), 2);
    assert_eq!(
        fs::read(destination.join("Media/take.wav")).unwrap(),
        b"audio"
    );
    let _ = fs::remove_dir_all(root);
}
