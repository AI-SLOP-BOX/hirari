

    #[test]
    fn export_import_round_trip_preserves_trimmed_source_length() {
        // A trimmed, warped clip whose source span (4800 from
        // offset 1200) matches neither derivation: the last warp
        // anchor would give 3600 - 1200 = 2400 and the timeline
        // length would give 2400, so the span must ride as the
        // custom sourceLength and survive both cycles. The plain
        // clip's span equals its timeline-derived length, so it
        // exports in the conventional attribute-free form and
        // still round-trips.
        let root = std::env::temp_dir().join(format!(
            "hirari-dawproject-source-length-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("tone.wav"), wav_bytes(9_600)).unwrap();
        let layout = r#"[{"id":7,"name":"Vocal","type":"Audio","regions":[]}]"#;
        let mut document =
            ProjectDocument::from_layout_json("Trimmed", 120.0, 48_000.0, layout).unwrap();
        document.regions.push(ProjectRegion {
            id: 43,
            track_id: 7,
            name: "Trimmed".to_string(),
            path: "tone.wav".to_string(),
            start: 4_800,
            length: 2_400,
            source_length: 4_800,
            source_sample_rate: 48_000,
            source_offset: 1_200,
            base_source_offset: 1_200,
            base_length: 9_600,
            base_start: Some(4_800),
            muted: false,
            locked: false,
            clip_gain: 1.0,
            fade_in_samples: 0,
            fade_out_samples: 0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: true,
            pitch_semitones: 0.0,
            reverse: false,
            loop_count: 1,
            sync_group: 0,
            processing_history: Vec::new(),
            range_edits: Vec::new(),
            audio_note_segments: Vec::new(),
        });
        document.regions.push(ProjectRegion {
            id: 44,
            track_id: 7,
            name: "Plain".to_string(),
            path: "tone.wav".to_string(),
            start: 9_600,
            length: 2_400,
            source_length: 2_400,
            source_sample_rate: 48_000,
            source_offset: 0,
            base_source_offset: 0,
            base_length: 9_600,
            base_start: Some(9_600),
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
        });
        document.warp_markers = vec![
            WarpMarkerContract {
                marker_id: "w0".to_string(),
                region_id: 43,
                source_sample: 1_200,
                timeline_sample: 4_800,
                algorithm: "linear-anchor-map".to_string(),
                pitch_semitones: 0.0,
                transient: false,
                analysis_generation: 0,
                cache_generation: 0,
            },
            WarpMarkerContract {
                marker_id: "w1".to_string(),
                region_id: 43,
                source_sample: 3_600,
                timeline_sample: 7_200,
                algorithm: "linear-anchor-map".to_string(),
                pitch_semitones: 0.0,
                transient: false,
                analysis_generation: 0,
                cache_generation: 0,
            },
        ];
        document.validate().unwrap();

        let archive = root.join("trimmed.dawproject");
        let report = export_dawproject_file(&document, &root.join("song.hirari"), &archive)
            .expect("export must succeed");
        assert_eq!(report.audio_clip_count, 2);
        let mut exported_project_xml = String::new();
        ZipArchive::new(File::open(&archive).unwrap())
            .unwrap()
            .by_name("project.xml")
            .unwrap()
            .read_to_string(&mut exported_project_xml)
            .unwrap();
        assert!(
            exported_project_xml.contains("sourceLength=\"0.100000000\""),
            "trimmed source length must export in seconds: {exported_project_xml}"
        );
        assert_eq!(
            exported_project_xml.matches("sourceLength=").count(),
            1,
            "only the trimmed clip may carry sourceLength: {exported_project_xml}"
        );
        assert!(
            !exported_project_xml.contains("sourceLength=\"0.050000000\""),
            "plain clip must keep the conventional form: {exported_project_xml}"
        );

        let destination = root.join("imported.hirari");
        import_dawproject_file(&archive, &destination, 48_000.0)
            .expect("the exported archive must import");
        let loaded = ProjectDocument::load(destination.to_str().unwrap()).unwrap();
        let trimmed = loaded
            .regions
            .iter()
            .find(|candidate| candidate.name == "Trimmed")
            .expect("trimmed region survives the round trip");
        assert_eq!(trimmed.start, 4_800);
        assert_eq!(trimmed.length, 2_400);
        assert_eq!(trimmed.source_offset, 1_200);
        assert_eq!(
            trimmed.source_length, 4_800,
            "trimmed source length must round-trip: {trimmed:?}"
        );
        let plain = loaded
            .regions
            .iter()
            .find(|candidate| candidate.name == "Plain")
            .expect("plain region survives the round trip");
        assert_eq!(plain.source_offset, 0);
        assert_eq!(
            plain.source_length, 2_400,
            "plain source length must round-trip through the derivation: {plain:?}"
        );
        assert_eq!(loaded.warp_markers.len(), 2);
        assert!(loaded
            .warp_markers
            .iter()
            .all(|marker| marker.region_id == trimmed.id));

        // Second cycle must be a fixed point for both spans.
        let archive2 = root.join("second.dawproject");
        export_dawproject_file(&loaded, &destination, &archive2).unwrap();
        let destination2 = root.join("imported2.hirari");
        import_dawproject_file(&archive2, &destination2, 48_000.0).unwrap();
        let loaded2 = ProjectDocument::load(destination2.to_str().unwrap()).unwrap();
        let trimmed2 = loaded2
            .regions
            .iter()
            .find(|candidate| candidate.name == "Trimmed")
            .expect("trimmed region survives the second cycle");
        assert_eq!(
            trimmed2.source_length, 4_800,
            "trimmed source length must be unchanged by the second cycle: {trimmed2:?}"
        );
        assert_eq!(trimmed2.source_offset, 1_200);
        let plain2 = loaded2
            .regions
            .iter()
            .find(|candidate| candidate.name == "Plain")
            .expect("plain region survives the second cycle");
        assert_eq!(
            plain2.source_length, 2_400,
            "plain source length must be unchanged by the second cycle: {plain2:?}"
        );
        let archive3 = root.join("third.dawproject");
        export_dawproject_file(&loaded2, &destination2, &archive3).unwrap();
        assert_eq!(
            fs::read(&archive2).unwrap(),
            fs::read(&archive3).unwrap(),
            "DAWproject export/import must reach a byte-stable fixed point"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn export_import_round_trip_preserves_a_symlinked_region_asset() {
        // The DAWproject seam follows a final-component symlink to a
        // regular file (is_file/File::open): export embeds the target
        // bytes, import extracts them beside the destination project.
        let root = std::env::temp_dir().join(format!(
            "hirari-dawproject-symlink-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let real_wav = root.join("external").join("real.wav");
        fs::create_dir_all(real_wav.parent().unwrap()).unwrap();
        fs::write(&real_wav, wav_bytes(4_800)).unwrap();
        let link = root.join("link.wav");
        std::os::unix::fs::symlink(&real_wav, &link).unwrap();

        let layout = r#"[{"id":7,"name":"Vocal","type":"Audio","regions":[]}]"#;
        let mut document =
            ProjectDocument::from_layout_json("Symlink", 120.0, 48_000.0, layout).unwrap();
        document.regions.push(ProjectRegion {
            id: 1,
            track_id: 7,
            name: "Vox".to_string(),
            path: link.to_string_lossy().into_owned(),
            start: 0,
            length: 4_800,
            source_length: 4_800,
            source_sample_rate: 48_000,
            source_offset: 0,
            base_source_offset: 0,
            base_length: 4_800,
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
        });
        document.validate().unwrap();

        let archive = root.join("symlink.dawproject");
        let report = export_dawproject_file(&document, &root.join("song.hirari"), &archive)
            .expect("export of a symlinked region must succeed");
        assert_eq!(report.embedded_media_count, 1);

        let destination = root.join("imported.hirari");
        import_dawproject_file(&archive, &destination, 48_000.0)
            .expect("the exported archive must import");
        let loaded = ProjectDocument::load(destination.to_str().unwrap()).unwrap();
        assert_eq!(loaded.regions.len(), 1);
        let media_path = root.join(&loaded.regions[0].path);
        assert_eq!(
            fs::read(&media_path).unwrap(),
            fs::read(&real_wav).unwrap(),
            "imported media must hold the symlink target's bytes"
        );

        // A broken symlink is refused promptly, naming the asset.
        let broken_link = root.join("broken.wav");
        std::os::unix::fs::symlink(root.join("external").join("gone.wav"), &broken_link)
            .unwrap();
        document.regions[0].path = broken_link.to_string_lossy().into_owned();
        let error = export_dawproject_file(
            &document,
            &root.join("song.hirari"),
            &root.join("broken.dawproject"),
        )
        .expect_err("export of a broken symlink must refuse");
        assert!(
            error.to_string().contains("broken.wav"),
            "the refusal must name the broken asset: {error}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    fn dawproject_fixture_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-dawproject-escape-{label}-{}-{}",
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

    fn document_with_region_path(path: String) -> ProjectDocument {
        let layout = r#"[{"id":7,"name":"Vocal","type":"Audio","regions":[]}]"#;
        let mut document =
            ProjectDocument::from_layout_json("Escape", 120.0, 48_000.0, layout).unwrap();
        document.regions.push(ProjectRegion {
            id: 1,
            track_id: 7,
            name: "Vox".to_string(),
            path,
            start: 0,
            length: 4_800,
            source_length: 4_800,
            source_sample_rate: 48_000,
            source_offset: 0,
            base_source_offset: 0,
            base_length: 4_800,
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
        });
        document.validate().unwrap();
        document
    }

    #[cfg(unix)]
    #[test]
    fn relative_symlink_to_external_file_is_refused_at_export() {
        // Mirrors the native save gate: a relative stored path whose
        // canonical target leaves the project directory must not be
        // embedded, even though the link itself sits inside it.
        let root = dawproject_fixture_dir("external");
        let project_dir = root.join("proj");
        fs::create_dir_all(&project_dir).unwrap();
        let real_wav = root.join("external").join("real.wav");
        fs::create_dir_all(real_wav.parent().unwrap()).unwrap();
        fs::write(&real_wav, wav_bytes(4_800)).unwrap();
        std::os::unix::fs::symlink(&real_wav, project_dir.join("link.wav")).unwrap();

        let document = document_with_region_path("link.wav".to_string());
        let archive = root.join("escape.dawproject");
        let error = export_dawproject_file(&document, &project_dir.join("song.hirari"), &archive)
            .expect_err("export of a relative symlink escaping the project must refuse");
        let message = error.to_string();
        assert!(
            message.contains("escapes the project directory") && message.contains("link.wav"),
            "the refusal must name the escaping asset: {message}"
        );
        assert!(!archive.exists(), "no archive may be published on refusal");

        // A broken relative symlink is still reported as missing media,
        // naming the asset (followed metadata cannot resolve at all).
        std::os::unix::fs::symlink(
            root.join("external").join("gone.wav"),
            project_dir.join("broken.wav"),
        )
        .unwrap();
        let document = document_with_region_path("broken.wav".to_string());
        let error = export_dawproject_file(
            &document,
            &project_dir.join("song.hirari"),
            &root.join("broken.dawproject"),
        )
        .expect_err("export of a broken relative symlink must refuse");
        assert!(
            error.to_string().contains("broken.wav"),
            "the refusal must name the broken asset: {error}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn relative_symlink_to_internal_file_uses_resolved_target_extension() {
        // Chosen extension semantics: the resolved target is the truth.
        // `link.flac` -> internal `real.wav` (real WAV bytes) is followed
        // and embedded under the target's `.wav` extension, never under
        // the link's misleading `.flac`.
        let root = dawproject_fixture_dir("internal-ext");
        let project_dir = root.join("proj");
        let real_wav = project_dir.join("audio").join("real.wav");
        fs::create_dir_all(real_wav.parent().unwrap()).unwrap();
        fs::write(&real_wav, wav_bytes(4_800)).unwrap();
        std::os::unix::fs::symlink(&real_wav, project_dir.join("link.flac")).unwrap();

        let document = document_with_region_path("link.flac".to_string());
        let archive = root.join("internal.dawproject");
        let report =
            export_dawproject_file(&document, &project_dir.join("song.hirari"), &archive)
                .expect("export of an in-project symlink must succeed");
        assert_eq!(report.embedded_media_count, 1);

        let mut zip = zip::ZipArchive::new(File::open(&archive).unwrap()).unwrap();
        let names: Vec<String> = (0..zip.len())
            .map(|index| zip.by_index(index).unwrap().name().unwrap_or_default().into_owned())
            .collect();
        assert!(
            names.iter().any(|name| name.ends_with(".wav")),
            "embedded media must carry the resolved target extension: {names:?}"
        );
        assert!(
            !names.iter().any(|name| name.ends_with(".flac")),
            "embedded media must not carry the link extension: {names:?}"
        );

        let destination = root.join("imported.hirari");
        import_dawproject_file(&archive, &destination, 48_000.0)
            .expect("the exported archive must import");
        let loaded = ProjectDocument::load(destination.to_str().unwrap()).unwrap();
        assert_eq!(loaded.regions.len(), 1);
        let media_path = root.join(&loaded.regions[0].path);
        assert_eq!(
            fs::read(&media_path).unwrap(),
            fs::read(&real_wav).unwrap(),
            "imported media must hold the symlink target's bytes"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_intermediate_root_spelling_accepts_inside_and_refuses_outside() {
        // Mirrors the archive seam: root spelling `ghost/../proj`
        // (no `ghost`) makes kernel stat/realpath fail on both the
        // root and the resolved spelling, even though the lexical
        // targets exist. Containment must be decided on
        // canonical-equivalent spellings instead of refusing.
        let root = dawproject_fixture_dir("rootspell");
        let project_dir = root.join("proj");
        fs::create_dir_all(&project_dir).unwrap();
        fs::write(project_dir.join("tone.wav"), wav_bytes(4_800)).unwrap();
        fs::write(root.join("outside.wav"), wav_bytes(4_800)).unwrap();
        let ghost_source_project = root
            .join("ghost")
            .join("..")
            .join("proj")
            .join("song.hirari");
        let ghost_root = root.join("ghost").join("..").join("proj");

        // Export level (document validation blanket-refuses relative
        // `..` stored paths, so the exportable spelling is plain):
        // a plain in-project path under a missing-intermediate root
        // exports instead of refusing.
        let document = document_with_region_path("tone.wav".to_string());
        let report = export_dawproject_file(
            &document,
            &ghost_source_project,
            &root.join("inside.dawproject"),
        )
        .expect("export via a missing-intermediate root must succeed in-project");
        assert_eq!(report.embedded_media_count, 1);

        // Export level, genuinely missing target under the same root
        // spelling: still refused as named missing media.
        let document = document_with_region_path("gone.wav".to_string());
        let error = export_dawproject_file(
            &document,
            &ghost_source_project,
            &root.join("gone.dawproject"),
        )
        .expect_err("export of missing media must refuse");
        let message = error.to_string();
        assert!(
            message.contains("missing") && message.contains("gone.wav"),
            "the refusal must name the missing asset: {message}"
        );

        // Export level, absolute stored path: unchanged, allowed
        // wherever it points under any root spelling.
        let document = document_with_region_path(
            root.join("outside.wav").to_string_lossy().into_owned(),
        );
        let report = export_dawproject_file(
            &document,
            &ghost_source_project,
            &root.join("absolute.dawproject"),
        )
        .expect("absolute media must export under any root spelling");
        assert_eq!(report.embedded_media_count, 1);

        // Seam level, `..` in the stored path (unreachable through
        // export's document validation): resolving back inside the
        // canonical-equivalent root is accepted and returns the
        // canonical target.
        let mut region = document_with_region_path("tone.wav".to_string()).regions[0].clone();
        region.path = "../proj/tone.wav".to_string();
        let resolved = resolve_region_path(&ghost_root, &region)
            .expect("in-project `..` path via a missing-intermediate root must resolve");
        assert_eq!(
            resolved,
            fs::canonicalize(project_dir.join("tone.wav")).unwrap()
        );

        // Seam level, `..` resolving outside the canonical-equivalent
        // root: refused by name.
        region.path = "../outside.wav".to_string();
        let error = resolve_region_path(&ghost_root, &region)
            .expect_err("escaping `..` path via a missing-intermediate root must refuse");
        let message = error.to_string();
        assert!(
            message.contains("escapes the project directory") && message.contains("outside.wav"),
            "the refusal must name the escaping asset: {message}"
        );

        // Seam level, genuinely missing target: still named missing.
        region.path = "../proj/gone.wav".to_string();
        let error = resolve_region_path(&ghost_root, &region)
            .expect_err("missing `..` path via a missing-intermediate root must refuse");
        let message = error.to_string();
        assert!(
            message.contains("missing") && message.contains("gone.wav"),
            "the refusal must name the missing asset: {message}"
        );

        let _ = fs::remove_dir_all(&root);
    }
