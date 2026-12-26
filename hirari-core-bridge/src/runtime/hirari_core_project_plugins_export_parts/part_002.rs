

impl HirariCore {


    /// Copies every referenced existing media file of the saved project
    /// document into `<project_dir>/Media/` and rewrites the document's
    /// region paths to the collected `Media/<name>` relative forms, then
    /// saves the document back to `project_path`. Transactional with
    /// respect to the document: all copies are made and verified (size +
    /// content checksum) before any path is rewritten or the file is
    /// saved, and a copy/verify/save failure removes the files copied by
    /// this run and leaves the saved document unchanged. Referenced
    /// files that do not exist (including relative paths escaping the
    /// project directory, which loading refuses) stay referenced
    /// verbatim, are listed in `missing`, and are never fabricated.
    /// Name collisions in `Media/` are suffixed (`take-1.wav`, ...) and
    /// differing content is never overwritten; an existing target with
    /// identical content is reused. A second run therefore copies
    /// nothing (`copied: 0`). The live engine session is not reloaded
    /// here: callers that own the session reload when it is clean, so
    /// unsaved edits are never silently discarded by a collect. The
    /// write goes through `SovereignPersistence::save_document` (the
    /// same atomic save `save_atomic` publishes with) rather than the
    /// file-backed admission gate, so media that is already missing
    /// does not block collecting the files that do exist; the rewritten
    /// document still passes full `validate()`.
    pub fn collect_media_diagnostic_json(&self, project_path: &str) -> String {
        fn failure(code: &str, message: String, retryable: bool) -> String {
            serde_json::json!({
                "ok": false,
                "code": code,
                "message": message,
                "retryable": retryable,
            })
            .to_string()
        }
        if project_path.trim().is_empty() || project_path.contains('\0') {
            return failure(
                "invalid_project_path",
                "project path must not be empty".to_owned(),
                false,
            );
        }
        let Ok(_project_transaction) = self.project_transaction.lock() else {
            return failure(
                "project_transaction_unavailable",
                "project transaction lock poisoned".to_owned(),
                true,
            );
        };
        let project_file = std::path::Path::new(project_path);
        if !project_file.is_file() {
            return failure(
                "project_not_found",
                format!("saved project file does not exist: {project_path}"),
                false,
            );
        }
        let project_dir = project_file
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."))
            .to_path_buf();
        let Ok(canonical_project_dir) = std::fs::canonicalize(&project_dir) else {
            return failure(
                "invalid_project_dir",
                format!("project directory does not exist: {}", project_dir.display()),
                false,
            );
        };
        let mut document =
            match crate::project::ProjectDocument::load(project_path) {
                Ok(document) => document,
                Err(error) => {
                    return failure(
                        "project_corrupt",
                        format!("saved project file could not be read as a project: {error}"),
                        false,
                    );
                }
            };
        let media_dir = project_dir.join("Media");
        let canonical_media_dir = std::fs::canonicalize(&media_dir).ok();

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum CollectStatus {
            NeedsCopy,
            Copied,
            AlreadyCollected,
            Missing,
        }
        struct PlannedSource {
            stored: String,
            resolved: std::path::PathBuf,
            key: std::path::PathBuf,
            status: CollectStatus,
            target_relative: Option<String>,
        }
        // Distinct referenced sources in first-appearance (document
        // region) order. Several regions sharing one file plan one copy.
        let mut planned: Vec<PlannedSource> = Vec::new();
        let mut planned_index: std::collections::HashMap<std::path::PathBuf, usize> =
            std::collections::HashMap::new();
        for region in &document.regions {
            let stored = region.path.clone();
            if stored.trim().is_empty() {
                continue;
            }
            let stored_path = std::path::Path::new(&stored);
            let escapes = !stored_path.is_absolute()
                && stored_path
                    .components()
                    .any(|component| component == std::path::Component::ParentDir);
            let resolved =
                crate::project::resolve_media_path(&stored, Some(&project_dir));
            let key = if escapes {
                resolved.clone()
            } else {
                std::fs::canonicalize(&resolved).unwrap_or_else(|_| resolved.clone())
            };
            if planned_index.contains_key(&key) {
                continue;
            }
            let (status, target_relative) = if escapes || !resolved.is_file() {
                (CollectStatus::Missing, None)
            } else if canonical_media_dir
                .as_ref()
                .is_some_and(|media| key.starts_with(media))
            {
                let relative = key
                    .strip_prefix(&canonical_project_dir)
                    .unwrap_or(&key);
                (
                    CollectStatus::AlreadyCollected,
                    Some(collect_media_relative_string(relative)),
                )
            } else {
                (CollectStatus::NeedsCopy, None)
            };
            planned_index.insert(key.clone(), planned.len());
            planned.push(PlannedSource {
                stored,
                resolved,
                key,
                status,
                target_relative,
            });
        }

        // Copy phase: nothing in the document has been rewritten yet, so
        // any failure below leaves the saved file untouched.
        let mut copied_files: Vec<std::path::PathBuf> = Vec::new();
        let cleanup_copied = |files: &[std::path::PathBuf]| {
            for file in files {
                let _ = std::fs::remove_file(file);
            }
        };
        if planned
            .iter()
            .any(|source| source.status == CollectStatus::NeedsCopy)
        {
            if let Err(error) = std::fs::create_dir_all(&media_dir) {
                return failure(
                    "media_dir_unavailable",
                    format!("could not create {}: {error}", media_dir.display()),
                    true,
                );
            }
        }
        let mut copied_count = 0usize;
        for source in &mut planned {
            if source.status != CollectStatus::NeedsCopy {
                continue;
            }
            let Some((source_len, source_checksum)) =
                collect_media_fingerprint(&source.resolved)
            else {
                cleanup_copied(&copied_files);
                return failure(
                    "collect_copy_failed",
                    format!("referenced media became unreadable: {}", source.stored),
                    true,
                );
            };
            let file_name = source
                .resolved
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "asset".to_owned());
            let stem = source
                .resolved
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "asset".to_owned());
            let extension = source
                .resolved
                .extension()
                .map(|ext| ext.to_string_lossy().into_owned());
            let mut suffix = 0u32;
            loop {
                let candidate_name = if suffix == 0 {
                    file_name.clone()
                } else {
                    match &extension {
                        Some(ext) => format!("{stem}-{suffix}.{ext}"),
                        None => format!("{stem}-{suffix}"),
                    }
                };
                let target = media_dir.join(&candidate_name);
                if std::fs::symlink_metadata(&target).is_ok() {
                    // Never overwrite differing content: reuse only an
                    // identical target, otherwise suffix and retry.
                    let identical = target.is_file()
                        && collect_media_fingerprint(&target)
                            == Some((source_len, source_checksum));
                    if identical {
                        source.status = CollectStatus::AlreadyCollected;
                        source.target_relative =
                            Some(format!("Media/{candidate_name}"));
                        break;
                    }
                    suffix += 1;
                    if suffix > 10_000 {
                        cleanup_copied(&copied_files);
                        return failure(
                            "collect_copy_failed",
                            format!(
                                "too many name collisions collecting {}",
                                source.stored
                            ),
                            true,
                        );
                    }
                    continue;
                }
                if let Err(error) = std::fs::copy(&source.resolved, &target) {
                    cleanup_copied(&copied_files);
                    return failure(
                        "collect_copy_failed",
                        format!("could not copy {} into {}: {error}", source.stored, target.display()),
                        true,
                    );
                }
                if collect_media_fingerprint(&target) != Some((source_len, source_checksum)) {
                    let _ = std::fs::remove_file(&target);
                    cleanup_copied(&copied_files);
                    return failure(
                        "collect_verify_failed",
                        format!("copied media failed verification: {}", target.display()),
                        true,
                    );
                }
                copied_files.push(target);
                copied_count += 1;
                source.status = CollectStatus::Copied;
                source.target_relative = Some(format!("Media/{candidate_name}"));
                break;
            }
        }

        // Rewrite phase: only verified copies (or sources already under
        // Media/) become relative document paths. Missing sources keep
        // their stored path verbatim.
        let target_by_key: std::collections::HashMap<&std::path::PathBuf, &str> = planned
            .iter()
            .filter_map(|source| {
                source
                    .target_relative
                    .as_deref()
                    .map(|target| (&source.key, target))
            })
            .collect();
        let mut clips_rewritten = 0usize;
        for region in &mut document.regions {
            let stored_path = std::path::Path::new(&region.path);
            if !stored_path.is_absolute()
                && stored_path
                    .components()
                    .any(|component| component == std::path::Component::ParentDir)
            {
                continue;
            }
            let resolved =
                crate::project::resolve_media_path(&region.path, Some(&project_dir));
            let key = std::fs::canonicalize(&resolved).unwrap_or(resolved);
            if let Some(target) = target_by_key.get(&key) {
                if region.path != *target {
                    region.path = (*target).to_owned();
                    clips_rewritten += 1;
                }
            }
        }
        if let Err(error) = document.validate() {
            cleanup_copied(&copied_files);
            return failure(
                "collect_document_invalid",
                format!("rewritten project would be invalid: {error}"),
                false,
            );
        }
        let saved = clips_rewritten > 0;
        if saved {
            if let Err(error) =
                crate::persistence::SovereignPersistence::save_document(project_path, &document)
            {
                cleanup_copied(&copied_files);
                return failure(
                    "collect_save_failed",
                    format!("could not save the collected project: {error}"),
                    true,
                );
            }
        }

        let missing: Vec<String> = planned
            .iter()
            .filter(|source| source.status == CollectStatus::Missing)
            .map(|source| source.stored.clone())
            .collect();
        let already_collected = planned
            .iter()
            .filter(|source| source.status == CollectStatus::AlreadyCollected)
            .count();
        let entries = planned
            .iter()
            .map(|source| {
                let status = match source.status {
                    CollectStatus::Copied => "copied",
                    CollectStatus::AlreadyCollected => "already_collected",
                    CollectStatus::Missing | CollectStatus::NeedsCopy => "missing",
                };
                serde_json::json!({
                    "source": source.stored,
                    "target": source.target_relative,
                    "status": status,
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({
            "ok": true,
            "operation": "collect_media",
            "project_dir": project_dir.to_string_lossy().into_owned(),
            "media_dir": "Media",
            "referenced": planned.len(),
            "copied": copied_count,
            "already_collected": already_collected,
            "missing_count": missing.len(),
            "missing": missing,
            "clips_rewritten": clips_rewritten,
            "saved": saved,
            "entries": entries,
        })
        .to_string()
    }

    /// Saved-version listing for the PROJECT page Versions card: the
    /// project-history commits reachable from HEAD (newest first, via
    /// `ProjectHistoryStore::log`), plus the current branch/head. Fields
    /// are the stored commit fields as-is (`commit_id`, `parent`,
    /// `branch`, `message`, `created_unix_seconds`, `snapshot_hash`) —
    /// no time conversion happens here. A project that has no history
    /// store yet lists empty (`ok: true`, no commits) and the probe
    /// deliberately does not open the store, because opening one would
    /// create the `.hirari/history` directories as a side effect of a
    /// paint-time read.
    pub fn project_versions_diagnostic_json(&self, project_path: &str) -> String {
        if project_path.trim().is_empty() || project_path.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_project_path\",\"retryable\":false}"
                .to_owned();
        }
        let Some(store) = open_existing_project_history(project_path) else {
            return serde_json::json!({
                "ok": true,
                "operation": "project_versions",
                "branch": "",
                "head": serde_json::Value::Null,
                "commits": [],
            })
            .to_string();
        };
        let listing = store.status().and_then(|status| {
            let head = status.head.clone();
            store.log(64).map(|commits| (status, head, commits))
        });
        match listing {
            Ok((status, head, commits)) => {
                let commits = commits
                    .iter()
                    .map(|commit| {
                        serde_json::json!({
                            "commit_id": commit.commit_id,
                            "parent": commit.parent,
                            "branch": commit.branch,
                            "message": commit.message,
                            "created_unix_seconds": commit.created_unix_seconds,
                            "snapshot_hash": commit.snapshot_hash,
                        })
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({
                    "ok": true,
                    "operation": "project_versions",
                    "branch": status.branch,
                    "head": head,
                    "commits": commits,
                })
                .to_string()
            }
            Err(error) => serde_json::json!({
                "ok": false,
                "code": "project_history_unavailable",
                "message": error.to_string(),
                "retryable": true,
            })
            .to_string(),
        }
    }

    /// Diff summary of one saved version against HEAD, for the Versions
    /// card's selected-commit readout: `ProjectHistoryStore::diff_commits`
    /// from the selected commit to the current HEAD. The response carries
    /// the changed section names as stored plus one lean entry per change
    /// (section/operation/entity only — hashes and field values stay in
    /// the store record, mirroring the diff struct's own bounded-fields
    /// rule). Callers painting this per frame should cache by
    /// (path, commit, head); each call loads two snapshots.
    pub fn project_version_diff_diagnostic_json(
        &self,
        project_path: &str,
        commit_id: &str,
    ) -> String {
        if project_path.trim().is_empty() || project_path.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_project_path\",\"retryable\":false}"
                .to_owned();
        }
        if commit_id.trim().is_empty() || commit_id.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_commit_id\",\"retryable\":false}".to_owned();
        }
        let Some(store) = open_existing_project_history(project_path) else {
            return serde_json::json!({
                "ok": false,
                "code": "project_history_unavailable",
                "message": "no project history for this project yet",
                "retryable": false,
            })
            .to_string();
        };
        let head = match store.status().and_then(|status| {
            status
                .head
                .ok_or_else(|| anyhow::anyhow!("project history has no HEAD commit yet"))
        }) {
            Ok(head) => head,
            Err(error) => {
                return serde_json::json!({
                    "ok": false,
                    "code": "no_head_commit",
                    "message": error.to_string(),
                    "retryable": false,
                })
                .to_string();
            }
        };
        match store.diff_commits(commit_id, &head) {
            Ok(diff) => {
                let changes = diff
                    .changes
                    .iter()
                    .map(|change| {
                        serde_json::json!({
                            "section": change.section,
                            "operation": change.operation,
                            "entity_id": change.entity_id,
                        })
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({
                    "ok": true,
                    "operation": "project_version_diff",
                    "from": diff.from,
                    "to": diff.to,
                    "changed_sections": diff.changed_sections,
                    "change_count": changes.len(),
                    "changes": changes,
                })
                .to_string()
            }
            Err(error) => serde_json::json!({
                "ok": false,
                "code": "project_version_diff_failed",
                "message": error.to_string(),
                "retryable": false,
            })
            .to_string(),
        }
    }

    /// Diff summary of one backup generation against the current
    /// saved project file, for the backups card's confirm row: the
    /// same `SnapshotDiff` machinery as `project_version_diff`
    /// (`ProjectHistoryStore::diff_documents`) over the two files'
    /// documents — the backup generation against the on-disk project
    /// file, never unsaved editor state. The response shape mirrors
    /// the versions diff (`changed_sections`, `change_count`,
    /// lean `changes` entries) with `from` naming the generation
    /// (`backup:{generation}`) and `to` the saved file. Read-only:
    /// neither file is mutated. Generation resolution goes through
    /// `PersistenceOrchestrator::recovery_candidates` — the same
    /// `.bak.{n}` listing the restore path uses — so no path math is
    /// duplicated here. Failures are codes: `current_project_missing`
    /// / `current_project_corrupt` for the saved file,
    /// `backup_generation_missing` / `backup_corrupt` for the
    /// generation. Callers painting this per frame should cache by
    /// (path, generation, current file mtime/len); each call loads
    /// two documents.
    pub fn backup_diff_diagnostic_json(&self, project_path: &str, generation: u32) -> String {
        fn failure(code: &str, message: String) -> String {
            serde_json::json!({
                "ok": false,
                "code": code,
                "message": message,
                "retryable": false,
            })
            .to_string()
        }
        if project_path.trim().is_empty() || project_path.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_project_path\",\"retryable\":false}"
                .to_owned();
        }
        if generation == 0 {
            return "{\"ok\":false,\"code\":\"invalid_generation\",\"retryable\":false}"
                .to_owned();
        }
        let project_file = std::path::Path::new(project_path);
        if !project_file.is_file() {
            return failure(
                "current_project_missing",
                format!("saved project file does not exist: {project_path}"),
            );
        }
        let candidates =
            match crate::persistence::PersistenceOrchestrator::recovery_candidates(project_path)
            {
                Ok(candidates) => candidates,
                Err(error) => {
                    return failure(
                        "backup_generation_missing",
                        format!("no backup generations readable for this project: {error}"),
                    );
                }
            };
        let Some(candidate) = candidates
            .into_iter()
            .find(|candidate| candidate.generation == generation)
        else {
            return failure(
                "backup_generation_missing",
                format!("backup generation {generation} does not exist for this project"),
            );
        };
        let current = match crate::project::ProjectDocument::load(project_path) {
            Ok(document) => document,
            Err(error) => {
                return failure(
                    "current_project_corrupt",
                    format!("saved project file could not be read as a project: {error}"),
                );
            }
        };
        let backup_path = candidate.path.to_string_lossy().into_owned();
        let backup = match crate::project::ProjectDocument::load(&backup_path) {
            Ok(document) => document,
            Err(error) => {
                return failure(
                    "backup_corrupt",
                    format!("backup generation {generation} could not be read as a project: {error}"),
                );
            }
        };
        let from = format!("backup:{generation}");
        match crate::project_history::ProjectHistoryStore::diff_documents(
            &backup,
            &current,
            &from,
            "saved_file",
        ) {
            Ok(diff) => {
                let changes = diff
                    .changes
                    .iter()
                    .map(|change| {
                        serde_json::json!({
                            "section": change.section,
                            "operation": change.operation,
                            "entity_id": change.entity_id,
                        })
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({
                    "ok": true,
                    "operation": "project_backup_diff",
                    "from": diff.from,
                    "to": diff.to,
                    "generation": generation,
                    "changed_sections": diff.changed_sections,
                    "change_count": changes.len(),
                    "changes": changes,
                })
                .to_string()
            }
            Err(error) => failure(
                "backup_diff_failed",
                format!("backup generation {generation} could not be diffed: {error}"),
            ),
        }
    }

    /// Restores one saved version into the live project: the store's
    /// `revert_and_restore`, then an engine reload from the restored
    /// file. Store semantics the caller must surface honestly: the
    /// current on-disk file bytes are snapshotted in memory only for
    /// rollback (they are NOT committed first), the file is replaced
    /// with the target snapshot, and the target is published as a new
    /// `revert {commit_id}` commit whose parent is the previous HEAD —
    /// so the previous HEAD stays reachable in `log`, but unsaved
    /// editor state that never reached the file is lost on reload.
    /// Failures before the file swap (identity mismatch, unknown
    /// commit, checksum) leave file and engine untouched, and a failed
    /// revert commit rolls the file bytes back; the one partial state
    /// is a successful revert whose engine reload fails, reported as
    /// `version_reload_failed` with the new commit id named.
    pub fn project_version_restore_diagnostic_json(
        &self,
        project_path: &str,
        commit_id: &str,
    ) -> String {
        if project_path.trim().is_empty() || project_path.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_project_path\",\"retryable\":false}"
                .to_owned();
        }
        if commit_id.trim().is_empty() || commit_id.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_commit_id\",\"retryable\":false}".to_owned();
        }
        let Some(store) = open_existing_project_history(project_path) else {
            return serde_json::json!({
                "ok": false,
                "code": "project_history_unavailable",
                "message": "no project history for this project yet",
                "retryable": false,
            })
            .to_string();
        };
        match store.revert_and_restore(project_path, commit_id) {
            Ok(new_commit) => {
                if self.load_project(project_path) {
                    serde_json::json!({
                        "ok": true,
                        "operation": "project_version_restore",
                        "restored_commit": commit_id,
                        "new_commit": new_commit.commit_id,
                        "message": new_commit.message,
                    })
                    .to_string()
                } else {
                    serde_json::json!({
                        "ok": false,
                        "code": "version_reload_failed",
                        "message": format!(
                            "version {} was restored to disk and history as commit {} \
                             but the engine could not reload it",
                            commit_id, new_commit.commit_id
                        ),
                        "restored_commit": commit_id,
                        "new_commit": new_commit.commit_id,
                    })
                    .to_string()
                }
            }
            Err(error) => serde_json::json!({
                "ok": false,
                "code": "project_version_restore_failed",
                "message": error.to_string(),
                "retryable": true,
            })
            .to_string(),
        }
    }


}
