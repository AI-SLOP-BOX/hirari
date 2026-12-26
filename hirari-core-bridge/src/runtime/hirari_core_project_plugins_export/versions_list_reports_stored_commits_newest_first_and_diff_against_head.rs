

#[cfg(test)]
mod versions_diagnostic_tests {
    use crate::project::ProjectDocument;
    use crate::project_history::ProjectHistoryStore;

    fn versions_fixture_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-versions-core-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("versions fixture dir");
        dir
    }

    /// Seeds two history commits over one project file: Alpha (bpm 91)
    /// then Beta (bpm 111), using the store's own `commit_file` exactly
    /// like the CLI does. Returns (dir, project_file, alpha_id, beta_id).
    fn seed_two_commits() -> (std::path::PathBuf, std::path::PathBuf, String, String) {
        let dir = versions_fixture_dir();
        let project_file = dir.join("Song.hirari");
        let alpha = ProjectDocument::from_layout_json("Alpha", 91.0, 48_000.0, "[]").unwrap();
        alpha
            .save_atomic(project_file.to_str().unwrap())
            .unwrap();
        let store = ProjectHistoryStore::open_project_file(&project_file).unwrap();
        let alpha_commit = store.commit_file(&project_file, "alpha-state").unwrap();

        let mut beta = alpha.clone();
        beta.metadata.name = "Beta".to_owned();
        beta.metadata.bpm = 111.0;
        beta.save_atomic(project_file.to_str().unwrap()).unwrap();
        let beta_commit = store.commit_file(&project_file, "beta-state").unwrap();
        assert_ne!(alpha_commit.commit_id, beta_commit.commit_id);
        (dir, project_file, alpha_commit.commit_id, beta_commit.commit_id)
    }

    fn parse_document(json: &str) -> serde_json::Value {
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{json} must parse: {error}"))
    }

    #[test]
    fn versions_list_reports_stored_commits_newest_first_and_diff_against_head() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let (dir, project_file, alpha_id, beta_id) = seed_two_commits();
        let path = project_file.to_str().unwrap();

        let document = parse_document(&core.project_versions_diagnostic_json(path));
        assert_eq!(document["ok"], true, "listing must succeed: {document}");
        assert_eq!(document["head"], beta_id, "HEAD is the newest commit");
        let commits = document["commits"].as_array().expect("commits array");
        assert_eq!(commits.len(), 2, "both seeded commits list: {commits:?}");
        assert_eq!(commits[0]["commit_id"], beta_id, "newest first");
        assert_eq!(commits[0]["message"], "beta-state");
        assert_eq!(
            commits[1]["commit_id"], alpha_id,
            "stored fields pass through as-is"
        );
        assert_eq!(commits[1]["message"], "alpha-state");
        assert_eq!(commits[1]["parent"], serde_json::Value::Null);
        assert!(
            commits[1]["created_unix_seconds"].as_u64().is_some_and(|secs| secs > 0),
            "created_unix_seconds is the stored wall-clock field: {commits:?}"
        );

        let diff = parse_document(&core.project_version_diff_diagnostic_json(path, &alpha_id));
        assert_eq!(diff["ok"], true, "diff must succeed: {diff}");
        assert_eq!(diff["from"], alpha_id);
        assert_eq!(diff["to"], beta_id, "diff target is the current HEAD");
        let sections = diff["changed_sections"]
            .as_array()
            .expect("changed_sections array");
        assert!(
            sections.iter().any(|section| section == "metadata"),
            "the bpm/name change must report the metadata section: {sections:?}"
        );
        assert!(
            diff["change_count"].as_u64().is_some_and(|count| count > 0),
            "changed sections carry store change entries: {diff}"
        );

        let self_diff = parse_document(&core.project_version_diff_diagnostic_json(path, &beta_id));
        assert_eq!(self_diff["ok"], true);
        assert_eq!(
            self_diff["changed_sections"].as_array().map(Vec::len),
            Some(0),
            "HEAD diffed against itself changes nothing: {self_diff}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn versions_restore_reverts_file_and_engine_and_keeps_previous_head_in_log() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let (dir, project_file, alpha_id, beta_id) = seed_two_commits();
        let path = project_file.to_str().unwrap();
        assert!(core.load_project(path), "Beta file must load into the engine");
        assert_eq!(core.get_tempo(), 111.0);

        let document =
            parse_document(&core.project_version_restore_diagnostic_json(path, &alpha_id));
        assert_eq!(document["ok"], true, "restore must succeed: {document}");
        assert_eq!(document["restored_commit"], alpha_id);
        let new_commit = document["new_commit"].as_str().expect("new commit id").to_owned();
        assert_ne!(new_commit, alpha_id);
        assert_ne!(new_commit, beta_id);

        assert_eq!(
            core.get_tempo(),
            91.0,
            "the engine reload must swap the tempo marker back to Alpha"
        );
        let restored = ProjectDocument::load(path).expect("restored file must load");
        assert_eq!(restored.metadata.name, "Alpha");

        // Store semantics: the restore is a NEW commit on top of Beta,
        // so Beta stays reachable as its parent in the log.
        let after = parse_document(&core.project_versions_diagnostic_json(path));
        let commits = after["commits"].as_array().expect("commits after restore");
        assert_eq!(commits.len(), 3, "revert adds one commit: {commits:?}");
        assert_eq!(commits[0]["commit_id"], new_commit);
        assert_eq!(commits[0]["message"], format!("revert {alpha_id}"));
        assert_eq!(commits[0]["parent"], beta_id, "previous HEAD is the parent");
        assert_eq!(commits[1]["commit_id"], beta_id);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn versions_restore_failure_leaves_file_engine_and_head_untouched() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let (dir, project_file, _alpha_id, beta_id) = seed_two_commits();
        let path = project_file.to_str().unwrap();
        assert!(core.load_project(path));
        assert_eq!(core.get_tempo(), 111.0);
        let file_before = std::fs::read(&project_file).expect("seeded project file");

        let bogus = "0".repeat(64);
        let document =
            parse_document(&core.project_version_restore_diagnostic_json(path, &bogus));
        assert_eq!(document["ok"], false, "unknown commit must refuse: {document}");

        assert_eq!(
            std::fs::read(&project_file).expect("project file after failure"),
            file_before,
            "a refused restore must not touch the project file"
        );
        assert_eq!(core.get_tempo(), 111.0, "the engine must not move either");
        let after = parse_document(&core.project_versions_diagnostic_json(path));
        assert_eq!(after["head"], beta_id, "HEAD must not move on failure");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn versions_on_a_project_without_history_list_empty_and_never_create_a_store() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = versions_fixture_dir();
        let project_file = dir.join("Song.hirari");
        ProjectDocument::from_layout_json("Solo", 120.0, 48_000.0, "[]")
            .unwrap()
            .save_atomic(project_file.to_str().unwrap())
            .unwrap();
        let path = project_file.to_str().unwrap();

        let document = parse_document(&core.project_versions_diagnostic_json(path));
        assert_eq!(document["ok"], true, "no history is an empty list, not an error: {document}");
        assert_eq!(document["commits"].as_array().map(Vec::len), Some(0));
        assert_eq!(document["head"], serde_json::Value::Null);
        assert!(
            !dir.join(".hirari/history").exists(),
            "a paint-time list must not create a history store"
        );

        let diff =
            parse_document(&core.project_version_diff_diagnostic_json(path, &"0".repeat(64)));
        assert_eq!(diff["ok"], false, "no store means no diff: {diff}");
        let restore =
            parse_document(&core.project_version_restore_diagnostic_json(path, &"0".repeat(64)));
        assert_eq!(restore["ok"], false, "no store means no restore: {restore}");
        assert!(
            !dir.join(".hirari/history").exists(),
            "diff/restore probes must not create a history store either"
        );

        assert_eq!(
            parse_document(&core.project_versions_diagnostic_json(""))["ok"],
            false,
            "an empty path is rejected, not listed"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod backup_diff_diagnostic_tests {
    fn backup_fixture_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-backup-diff-core-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("backup-diff fixture dir");
        dir
    }

    fn parse_document(json: &str) -> serde_json::Value {
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{json} must parse: {error}"))
    }

    /// Two engine saves (track renamed between them) so generation 1
    /// holds the first save. Returns (dir, project_file_text).
    fn seed_two_saves(core: &crate::HirariCore, dir: &std::path::Path) -> String {
        let project_file = dir.join("Song.hirari");
        let path = project_file.to_str().unwrap().to_owned();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "backup-alpha-track"));
        assert!(core.set_tempo(91.0));
        assert!(core.save_project(&path), "first save must succeed");
        assert!(core.set_track_name(track, "backup-beta-track"));
        assert!(core.set_tempo(111.0));
        assert!(core.save_project(&path), "second save must succeed");
        assert!(
            std::path::Path::new(&format!("{path}.bak.1")).is_file(),
            "the second save must rotate generation 1 beside the project"
        );
        path
    }

    #[test]
    fn backup_diff_names_changed_sections_and_mutates_neither_file() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = backup_fixture_dir();
        let path = seed_two_saves(&core, &dir);
        let current_before = std::fs::read(&path).expect("current file");
        let backup_before = std::fs::read(format!("{path}.bak.1")).expect("backup file");

        let diff = parse_document(&core.backup_diff_diagnostic_json(&path, 1));
        assert_eq!(diff["ok"], true, "diff must succeed: {diff}");
        assert_eq!(diff["operation"], "project_backup_diff");
        assert_eq!(diff["from"], "backup:1");
        assert_eq!(diff["to"], "saved_file");
        assert_eq!(diff["generation"], 1);
        let sections = diff["changed_sections"]
            .as_array()
            .expect("changed_sections array");
        assert!(
            sections.iter().any(|section| section == "tracks"),
            "the track rename must report the tracks section: {sections:?}"
        );
        assert!(
            diff["change_count"].as_u64().is_some_and(|count| count > 0),
            "changed sections carry change entries: {diff}"
        );
        let changes = diff["changes"].as_array().expect("changes array");
        assert!(
            changes
                .iter()
                .any(|change| change["section"] == "tracks"),
            "lean change entries name the section too: {changes:?}"
        );

        assert_eq!(
            std::fs::read(&path).expect("current file after diff"),
            current_before,
            "a diff must never mutate the saved file"
        );
        assert_eq!(
            std::fs::read(format!("{path}.bak.1")).expect("backup file after diff"),
            backup_before,
            "a diff must never mutate the backup file"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_diff_of_an_identical_generation_reports_zero_changes() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = backup_fixture_dir();
        let path = seed_two_saves(&core, &dir);
        // Make generation 1 byte-identical to the saved file.
        std::fs::copy(&path, format!("{path}.bak.1")).expect("identical generation fixture");

        let diff = parse_document(&core.backup_diff_diagnostic_json(&path, 1));
        assert_eq!(diff["ok"], true, "identical diff must succeed: {diff}");
        assert_eq!(
            diff["changed_sections"].as_array().map(Vec::len),
            Some(0),
            "identical documents differ nowhere: {diff}"
        );
        assert_eq!(diff["change_count"], 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_diff_corrupt_backup_is_an_honest_code_not_an_empty_diff() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = backup_fixture_dir();
        let path = seed_two_saves(&core, &dir);
        std::fs::write(format!("{path}.bak.1"), b"not a project document")
            .expect("corrupt generation fixture");

        let diff = parse_document(&core.backup_diff_diagnostic_json(&path, 1));
        assert_eq!(diff["ok"], false, "corrupt backup must refuse: {diff}");
        assert_eq!(diff["code"], "backup_corrupt");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_diff_missing_generation_and_missing_current_are_codes() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = backup_fixture_dir();
        let path = seed_two_saves(&core, &dir);

        let missing = parse_document(&core.backup_diff_diagnostic_json(&path, 99));
        assert_eq!(missing["ok"], false, "unknown generation must refuse: {missing}");
        assert_eq!(missing["code"], "backup_generation_missing");

        let gone = dir.join("gone.hirari");
        let current_missing =
            parse_document(&core.backup_diff_diagnostic_json(gone.to_str().unwrap(), 1));
        assert_eq!(
            current_missing["ok"], false,
            "a missing saved file must refuse: {current_missing}"
        );
        assert_eq!(current_missing["code"], "current_project_missing");

        assert_eq!(
            parse_document(&core.backup_diff_diagnostic_json("", 1))["code"],
            "invalid_project_path",
            "an empty path is rejected like the versions diff"
        );
        assert_eq!(
            parse_document(&core.backup_diff_diagnostic_json(&path, 0))["code"],
            "invalid_generation",
            "generation zero names no backup"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod live_archive_tests {
    use super::*;

    fn archive_fixture_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-live-archive-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("archive fixture dir");
        dir
    }

    fn write_constant_wav(path: &std::path::Path, sample: i16, frames: u32) {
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
            std::fs::create_dir_all(parent).expect("wav parent dir");
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    #[cfg(unix)]
    #[test]
    fn relative_symlink_escaping_project_is_refused_by_name_with_no_package() {
        let root = archive_fixture_dir("escaping");
        let project_dir = root.join("proj");
        let external_wav = root.join("external").join("real.wav");
        write_constant_wav(&external_wav, 256, 4800);
        let link = project_dir.join("audio").join("link.wav");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&external_wav, &link).unwrap();
        let archive_root = root.join("archive-out");

        let error = archive_collect_live_sources(
            &project_dir,
            &["audio/link.wav".to_owned()],
            &archive_root,
        )
        .expect_err("a relative symlink escaping the project must refuse");
        let message = error.to_string();
        assert!(
            message.contains("escapes the project directory") && message.contains("link.wav"),
            "the refusal must name the escaping asset: {message}"
        );
        assert!(
            !archive_root.exists(),
            "a refused archive must leave no package behind"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn relative_symlink_resolving_inside_project_is_packaged_by_content() {
        let root = archive_fixture_dir("internal");
        let project_dir = root.join("proj");
        let internal_wav = project_dir.join("audio").join("real.wav");
        write_constant_wav(&internal_wav, -256, 4800);
        let link = project_dir.join("audio").join("link.wav");
        std::os::unix::fs::symlink(&internal_wav, &link).unwrap();
        let archive_root = root.join("archive-out");

        let (collected, manifest) = archive_collect_live_sources(
            &project_dir,
            &["audio/link.wav".to_owned()],
            &archive_root,
        )
        .expect("an in-project symlink must collect");
        assert_eq!(collected, 1);
        assert_eq!(
            std::fs::read(archive_root.join("Assets").join("link.wav")).expect("collected link"),
            std::fs::read(&internal_wav).expect("internal source"),
            "the followed target's bytes are packaged under the stored name"
        );
        assert!(
            manifest.contains("audio/link.wav\tAssets/link.wav\tcollected"),
            "manifest must record the collected mapping: {manifest}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn absolute_path_outside_project_is_accepted() {
        let root = archive_fixture_dir("absolute");
        let project_dir = root.join("proj");
        std::fs::create_dir_all(&project_dir).unwrap();
        let external_wav = root.join("external").join("real.wav");
        write_constant_wav(&external_wav, 512, 4800);
        let archive_root = root.join("archive-out");
        let source = external_wav.to_string_lossy().into_owned();

        let (collected, manifest) =
            archive_collect_live_sources(&project_dir, &[source.clone()], &archive_root)
                .expect("an absolute stored path is allowed wherever it points");
        assert_eq!(collected, 1);
        assert_eq!(
            std::fs::read(archive_root.join("Assets").join("real.wav")).expect("collected real"),
            std::fs::read(&external_wav).expect("external source")
        );
        assert!(
            manifest.contains(&format!("{source}\tAssets/real.wav\tcollected")),
            "manifest must record the collected mapping: {manifest}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn broken_relative_symlink_is_named_missing_not_refused() {
        let root = archive_fixture_dir("broken");
        let project_dir = root.join("proj");
        let link = project_dir.join("audio").join("broken.wav");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(root.join("external").join("gone.wav"), &link).unwrap();
        let archive_root = root.join("archive-out");

        let (collected, manifest) = archive_collect_live_sources(
            &project_dir,
            &["audio/broken.wav".to_owned()],
            &archive_root,
        )
        .expect("a broken symlink must be named missing, not refuse the archive");
        assert_eq!(collected, 0);
        assert!(
            manifest.contains("audio/broken.wav\tAssets/broken.wav\tmissing"),
            "manifest must name the missing asset: {manifest}"
        );
        assert!(
            !archive_root.join("Assets").join("broken.wav").exists(),
            "no bytes are fabricated for a missing asset"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn freeze_and_openutau_sources_are_extracted_and_collected() {
        let root = archive_fixture_dir("freeze");
        let project_dir = root.join("proj");
        for relative in [
            "audio/take.wav",
            "freeze/take-freeze.wav",
            "vocals/source.ust",
            "vocals/rendered.wav",
        ] {
            let path = project_dir.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("bytes of {relative}")).unwrap();
        }
        let layout = serde_json::json!([
            {
                "id": 1,
                "frozen": true,
                "frozen_path": "freeze/take-freeze.wav",
                "regions": [{"id": 10, "path": "audio/take.wav"}],
            },
            {
                "id": 2,
                "frozen": false,
                "frozen_path": "freeze/ignored.wav",
                "regions": [],
            },
        ]);
        let vocal_pairs: Vec<(&str, &str)> = vec![
            ("vocals/source.ust", "vocals/rendered.wav"),
            ("", "vocals/rendered.wav"),
        ];
        let sources = archive_live_source_paths(&layout, &vocal_pairs);
        assert_eq!(
            sources,
            vec![
                "audio/take.wav".to_owned(),
                "freeze/take-freeze.wav".to_owned(),
                "vocals/source.ust".to_owned(),
                "vocals/rendered.wav".to_owned(),
                // The second vocal row's rendered path is a repeat
                // occurrence: extraction keeps per-occurrence order,
                // the collector copies it once.
                "vocals/rendered.wav".to_owned(),
            ],
            "regions, then frozen tracks' artifacts, then vocal paths; \
             an unfrozen track's frozen_path and empty paths are excluded"
        );

        let archive_root = root.join("archive-out");
        let (collected, manifest) =
            archive_collect_live_sources(&project_dir, &sources, &archive_root)
                .expect("freeze and vocal artifacts must collect through the checked seam");
        assert_eq!(collected, 4);
        for name in ["take.wav", "take-freeze.wav", "source.ust", "rendered.wav"] {
            assert!(
                archive_root.join("Assets").join(name).is_file(),
                "collected asset must exist: {name}"
            );
        }
        assert!(
            manifest.contains("freeze/take-freeze.wav\tAssets/take-freeze.wav\tcollected"),
            "manifest must record the freeze artifact: {manifest}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn archive_project_end_to_end_collects_absolute_region() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let root = archive_fixture_dir("end-to-end");
        let project_dir = root.join("proj");
        let media = project_dir.join("audio").join("tone.wav");
        write_constant_wav(&media, 256, 4800);
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.add_region(track, &media.to_string_lossy(), 0.0));
        std::fs::create_dir_all(&project_dir).unwrap();
        let project_path = project_dir.join("session.hirari");
        assert!(core.save_project(&project_path.to_string_lossy()));
        let archive_root = root.join("archive-out");

        let collected = core
            .archive_project(
                &project_path.to_string_lossy(),
                &archive_root.to_string_lossy(),
            )
            .expect("live archive must collect the referenced media");
        assert_eq!(collected, 1);
        assert_eq!(
            std::fs::read(archive_root.join("Assets").join("tone.wav")).expect("collected tone"),
            std::fs::read(&media).expect("source tone")
        );
        assert!(
            archive_root.join("session.hirari").is_file(),
            "the project file itself is copied"
        );
        let manifest =
            std::fs::read_to_string(archive_root.join("archive-manifest.tsv")).expect("manifest");
        assert!(
            manifest.contains("\tAssets/tone.wav\tcollected"),
            "manifest must record the collected asset: {manifest}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
