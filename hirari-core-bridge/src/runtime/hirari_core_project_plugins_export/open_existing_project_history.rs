use super::*;include!("export_musicxml.rs");
include!("collect_media_diagnostic_json.rs");


/// Opens the project-history store beside `project_path` only when one
/// already exists. The existence probe is the `HEAD` file
/// `open_at_root` writes on creation: without it there is no store to
/// read, and opening one would create `.hirari/history` as a side
/// effect of a list/diff read. Callers that publish history
/// (`revert_and_restore` inside the restore diagnostic) only run after
/// this probe passes, so they never create a store implicitly either.
fn open_existing_project_history(
    project_path: &str,
) -> Option<crate::project_history::ProjectHistoryStore> {
    let parent = std::path::Path::new(project_path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    if !parent
        .join(".hirari")
        .join("history")
        .join("HEAD")
        .is_file()
    {
        return None;
    }
    crate::project_history::ProjectHistoryStore::open_project_file(project_path).ok()
}

/// Upper bound on the project-folder listing one media-pool read
/// returns, so a huge folder cannot make a paint-time diagnostic walk
/// unbounded.
const MEDIA_POOL_MAX_FILES: usize = 8192;

/// The library scan's audio extension set (`collect_audio_files` in
/// the preview runtime), shared by the clip filter and the orphan
/// folder walk so both sides agree on what counts as media.
fn media_pool_audio_extension(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "wav" | "wave" | "aif" | "aiff" | "flac" | "mp3" | "ogg" | "oga" | "m4a" | "aac"
            )
        })
}

/// `(len, checksum)` identity of one media file for Collect Media's
/// never-overwrite-differing-content rule and post-copy verification.
/// Reuses the freeze cache's SHA-256-derived checksum; collecting is an
/// explicit user action (unlike the paint-time pool read), so reading
/// the bytes here is acceptable.
fn collect_media_fingerprint(path: &std::path::Path) -> Option<(u64, u64)> {
    let len = std::fs::metadata(path).ok()?.len();
    let bytes = std::fs::read(path).ok()?;
    Some((
        len,
        crate::persistence::PersistenceOrchestrator::calculate_checksum(&bytes),
    ))
}

/// A collected target as stored in the document: project-relative with
/// `/` separators on every platform.
fn collect_media_relative_string(relative: &std::path::Path) -> String {
    let text = relative.to_string_lossy().into_owned();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text
    }
}

/// Every media path the live archive collects, in manifest order:
/// layout region paths (track order), then freeze artifacts
/// (`frozen_path` on tracks the layout marks `frozen` — the same
/// derivation `ProjectDocument::from_layout_json` turns into
/// `freeze_artifacts`), then OpenUTAU vocal source/rendered paths.
/// `vocal_pairs` are `(source_path, rendered_audio_path)` rows from the
/// live OpenUTAU mirror, taken by the caller so this stays a pure
/// extraction over the two shapes already at the archive seam.
fn archive_live_source_paths(
    layout: &serde_json::Value,
    vocal_pairs: &[(&str, &str)],
) -> Vec<String> {
    let mut sources = Vec::new();
    let Some(tracks) = layout.as_array() else {
        return sources;
    };
    for track in tracks {
        if let Some(regions) = track.get("regions").and_then(|v| v.as_array()) {
            for region in regions {
                if let Some(path) = region
                    .get("path")
                    .and_then(|v| v.as_str())
                    .filter(|p| !p.is_empty())
                {
                    sources.push(path.to_owned());
                }
            }
        }
    }
    for track in tracks {
        if track.get("frozen").and_then(|v| v.as_bool()) == Some(true) {
            if let Some(path) = track
                .get("frozen_path")
                .and_then(|v| v.as_str())
                .filter(|p| !p.trim().is_empty())
            {
                sources.push(path.to_owned());
            }
        }
    }
    for (source_path, rendered_audio_path) in vocal_pairs {
        for path in [*source_path, *rendered_audio_path] {
            if !path.trim().is_empty() {
                sources.push(path.to_owned());
            }
        }
    }
    sources
}

/// Containment-checked collector behind `archive_project`, applying the
/// packaged-archive seam's rule (`ProjectArchive::plan`/
/// `resolve_path_checked`) to the live UI archive: a *relative* stored
/// path must canonical-resolve inside the project root — a relative
/// in-project symlink to an external file is refused by name *before*
/// the archive directory is created or anything is copied, instead of
/// embedding the external bytes. Absolute paths are allowed wherever
/// they point; followed symlinks are accepted by content when they
/// resolve inside; missing/broken paths pass resolution through and
/// are recorded `missing`. Copies are SHA-256-verified against the
/// source after copying (and a mismatch removes the copy and refuses),
/// mirroring `ProjectArchive::create`. Returns the number of distinct
/// files copied and the manifest text (`source\tarchived\tstatus`
/// lines, one per occurrence, duplicates reusing the first target).
fn archive_collect_live_sources(
    project_root: &std::path::Path,
    sources: &[String],
    archive_root: &std::path::Path,
) -> anyhow::Result<(usize, String)> {
    use std::collections::{HashMap, HashSet};
    use std::fs;
    use std::path::PathBuf;

    struct Planned {
        source: String,
        resolved: PathBuf,
        target: PathBuf,
        present: bool,
    }

    let assets = archive_root.join("Assets");
    let mut planned: Vec<Planned> = Vec::new();
    let mut planned_index: HashMap<String, usize> = HashMap::new();
    let mut planned_targets: HashSet<PathBuf> = HashSet::new();
    let mut manifest = String::from("source\tarchived\tstatus\n");

    // Plan phase: resolve and name every source before writing
    // anything, so a containment refusal leaves no partial archive.
    for source in sources {
        if let Some(&index) = planned_index.get(source) {
            let entry = &planned[index];
            manifest.push_str(&format!(
                "{}\t{}\t{}\n",
                source,
                entry
                    .target
                    .strip_prefix(archive_root)
                    .unwrap_or(&entry.target)
                    .display(),
                if entry.present { "collected" } else { "missing" }
            ));
            continue;
        }
        let resolved =
            crate::project_archive::ProjectArchive::checked_dependency_path(project_root, source)?;
        let present = fs::metadata(&resolved).is_ok_and(|metadata| metadata.is_file());
        let file_name = resolved
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("asset");
        let stem = resolved
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("asset");
        let ext = resolved
            .extension()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        let mut target = assets.join(file_name);
        let mut suffix = 1u32;
        while target.exists() || planned_targets.contains(&target) {
            target = assets.join(if ext.is_empty() {
                format!("{stem}-{suffix}")
            } else {
                format!("{stem}-{suffix}.{ext}")
            });
            suffix += 1;
        }
        planned_targets.insert(target.clone());
        manifest.push_str(&format!(
            "{}\t{}\t{}\n",
            source,
            target.strip_prefix(archive_root).unwrap_or(&target).display(),
            if present { "collected" } else { "missing" }
        ));
        planned_index.insert(source.clone(), planned.len());
        planned.push(Planned {
            source: source.clone(),
            resolved,
            target,
            present,
        });
    }

    fs::create_dir_all(archive_root)?;
    fs::create_dir_all(&assets)?;

    // Copy phase: hash the source, copy, then verify the copy's size
    // and hash (the `ProjectArchive::create` post-copy compare). A
    // mismatch removes the unverified copy and refuses the archive.
    let mut collected = 0usize;
    for entry in &planned {
        if !entry.present {
            continue;
        }
        let source_hash = crate::project_archive::ProjectArchive::dependency_sha256(&entry.resolved)
            .with_context(|| format!("could not read media {}", entry.source))?;
        let source_len = fs::metadata(&entry.resolved)
            .with_context(|| format!("could not read media {}", entry.source))?
            .len();
        fs::copy(&entry.resolved, &entry.target).with_context(|| {
            format!(
                "could not copy {} into {}",
                entry.source,
                entry.target.display()
            )
        })?;
        let copied_hash = crate::project_archive::ProjectArchive::dependency_sha256(&entry.target)
            .with_context(|| format!("could not read copied media {}", entry.target.display()))?;
        let copied_len = fs::metadata(&entry.target)?.len();
        if copied_len != source_len || copied_hash != source_hash {
            let _ = fs::remove_file(&entry.target);
            anyhow::bail!(
                "archived media failed verification: {} (source {})",
                entry.target.display(),
                entry.source
            );
        }
        collected += 1;
    }
    Ok((collected, manifest))
}

/// Whether a clip's stored path names an existing file. Relative
/// paths resolve against the project folder first (the saved-project
/// convention), then as-is.
fn media_pool_file_exists(stored: &str, project_dir: Option<&std::path::Path>) -> bool {
    let path = std::path::Path::new(stored);
    if path.is_file() {
        return true;
    }
    if path.is_absolute() {
        return false;
    }
    project_dir.is_some_and(|dir| dir.join(path).is_file())
}

/// Recursive best-effort listing like the library scan's collector:
/// symlinks are not followed, unreadable subdirectories are skipped,
/// and the walk stops at [`MEDIA_POOL_MAX_FILES`].
fn collect_media_pool_files(
    dir: &std::path::Path,
    out: &mut Vec<std::path::PathBuf>,
    truncated: &mut bool,
) {
    if *truncated {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *truncated {
            return;
        }
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            collect_media_pool_files(&path, out, truncated);
        } else if media_pool_audio_extension(&path) {
            if out.len() >= MEDIA_POOL_MAX_FILES {
                *truncated = true;
                return;
            }
            out.push(path);
        }
    }
}

#[cfg(test)]
mod media_pool_diagnostic_tests {
    use super::*;

    fn write_constant_wav(path: &std::path::Path, frames: u32) {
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
            wav.extend_from_slice(&256i16.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    #[test]
    fn media_pool_lists_shared_missing_and_project_files() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = std::env::temp_dir().join(format!(
            "hirari-media-pool-core-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("pool fixture dir");
        let shared = dir.join("shared.wav");
        let missing = dir.join("gone.wav");
        let orphan = dir.join("orphan.wav");
        write_constant_wav(&shared, 4800);
        write_constant_wav(&missing, 4800);
        std::fs::write(&orphan, b"not referenced").expect("orphan fixture");
        std::fs::write(dir.join("notes.txt"), b"not media").expect("txt fixture");

        let track_a = core.add_audio_track();
        let track_b = core.add_audio_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        assert!(core.add_region(track_a, &shared.to_string_lossy(), 0.0));
        assert!(core.add_region(track_b, &shared.to_string_lossy(), 0.0));
        assert!(core.add_region(track_a, &missing.to_string_lossy(), 4.0));
        std::fs::remove_file(&missing).expect("missing fixture removal");

        let document: serde_json::Value =
            serde_json::from_str(&core.media_pool_diagnostic_json(&dir.to_string_lossy()))
                .expect("media pool document must parse");
        assert_eq!(document.get("ok").and_then(serde_json::Value::as_bool), Some(true));
        let clips = document
            .get("clips")
            .and_then(serde_json::Value::as_array)
            .expect("clips array");
        let shared_text = shared.to_string_lossy().into_owned();
        let shared_clips: Vec<_> = clips
            .iter()
            .filter(|clip| {
                clip.get("path").and_then(serde_json::Value::as_str)
                    == Some(shared_text.as_str())
            })
            .collect();
        assert_eq!(shared_clips.len(), 2, "shared file must back two clips: {clips:?}");
        assert!(
            shared_clips
                .iter()
                .all(|clip| clip.get("exists").and_then(serde_json::Value::as_bool) == Some(true)),
            "shared file exists: {shared_clips:?}"
        );
        let missing_clips: Vec<_> = clips
            .iter()
            .filter(|clip| {
                clip.get("path")
                    .and_then(|path| path.as_str())
                    .is_some_and(|path| path.ends_with("gone.wav"))
            })
            .collect();
        assert_eq!(missing_clips.len(), 1);
        assert_eq!(
            missing_clips[0].get("exists").and_then(serde_json::Value::as_bool),
            Some(false),
            "deleted source must report exists=false"
        );

        let files: Vec<&str> = document
            .get("project_files")
            .and_then(serde_json::Value::as_array)
            .expect("project_files array")
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect();
        assert!(files.iter().any(|path| path.ends_with("orphan.wav")), "orphan listed: {files:?}");
        assert!(files.iter().any(|path| path.ends_with("shared.wav")), "shared listed: {files:?}");
        assert!(
            !files.iter().any(|path| path.ends_with("notes.txt")),
            "non-audio files stay out of the pool walk: {files:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn media_pool_rejects_nul_project_dir() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let document: serde_json::Value =
            serde_json::from_str(&core.media_pool_diagnostic_json("bad\0dir"))
                .expect("rejection document must parse");
        assert_eq!(document.get("ok").and_then(serde_json::Value::as_bool), Some(false));
    }
}

#[cfg(test)]
mod collect_media_tests {
    use super::*;

    fn collect_fixture_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-collect-media-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("collect fixture dir");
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

    fn parse_document(json: &str) -> serde_json::Value {
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{json} must parse: {error}"))
    }

    fn saved_region_paths(project_path: &std::path::Path) -> Vec<String> {
        crate::project::ProjectDocument::load(&project_path.to_string_lossy())
            .expect("saved project must load as a document")
            .regions
            .iter()
            .map(|region| region.path.clone())
            .collect()
    }

    /// Seeds one saved project referencing `files` (added in order at
    /// successive beats on one track) and returns the core + file path.
    fn seed_saved_project(
        project_dir: &std::path::Path,
        files: &[&std::path::Path],
    ) -> (crate::HirariCore, std::path::PathBuf) {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        for (index, file) in files.iter().enumerate() {
            assert!(
                core.add_region(track, &file.to_string_lossy(), index as f64 * 4.0),
                "region for {} must be added",
                file.display()
            );
        }
        std::fs::create_dir_all(project_dir).expect("project fixture dir");
        let project_path = project_dir.join("session.hirari");
        assert!(
            core.save_project(&project_path.to_string_lossy()),
            "seed project must save"
        );
        (core, project_path)
    }

    #[test]
    fn collect_copies_rewrites_and_second_run_copies_nothing() {
        let root = collect_fixture_dir("basic");
        let project_dir = root.join("proj");
        let external = root.join("external");
        let a_wav = external.join("a.wav");
        let b_wav = external.join("b.wav");
        write_constant_wav(&a_wav, 256, 4800);
        write_constant_wav(&b_wav, -256, 4800);
        let (core, project_path) = seed_saved_project(&project_dir, &[&a_wav, &b_wav]);

        let result = parse_document(&core.collect_media_diagnostic_json(
            &project_path.to_string_lossy(),
        ));
        assert_eq!(result["ok"], true, "collect must succeed: {result}");
        assert_eq!(result["copied"], 2, "both files copied once: {result}");
        assert_eq!(result["already_collected"], 0, "{result}");
        assert_eq!(result["missing_count"], 0, "{result}");
        assert_eq!(result["referenced"], 2, "{result}");
        assert_eq!(result["clips_rewritten"], 2, "{result}");
        assert_eq!(
            saved_region_paths(&project_path),
            vec![
                "Media/a.wav".to_owned(),
                "Media/b.wav".to_owned()
            ],
            "document paths must be rewritten relative to Media/"
        );
        assert_eq!(
            std::fs::read(project_dir.join("Media").join("a.wav")).expect("collected a.wav"),
            std::fs::read(&a_wav).expect("source a.wav"),
            "collected bytes must match the source"
        );
        assert_eq!(
            std::fs::read(project_dir.join("Media").join("b.wav")).expect("collected b.wav"),
            std::fs::read(&b_wav).expect("source b.wav"),
        );

        let second = parse_document(&core.collect_media_diagnostic_json(
            &project_path.to_string_lossy(),
        ));
        assert_eq!(second["ok"], true, "second collect must succeed: {second}");
        assert_eq!(second["copied"], 0, "second run must be idempotent: {second}");
        assert_eq!(second["already_collected"], 2, "{second}");
        assert_eq!(second["clips_rewritten"], 0, "{second}");
        assert_eq!(
            saved_region_paths(&project_path),
            vec!["Media/a.wav".to_owned(), "Media/b.wav".to_owned()],
            "paths stay collected after the second run"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn collect_suffixes_collisions_and_keeps_missing_referenced() {
        let root = collect_fixture_dir("collision");
        let project_dir = root.join("proj");
        let first = root.join("one").join("take.wav");
        let second_source = root.join("two").join("take.wav");
        let missing = root.join("gone.wav");
        write_constant_wav(&first, 256, 4800);
        write_constant_wav(&second_source, -512, 9600);
        write_constant_wav(&missing, 128, 4800);
        let (core, project_path) =
            seed_saved_project(&project_dir, &[&first, &second_source, &missing]);
        let missing_stored = missing.to_string_lossy().into_owned();
        std::fs::remove_file(&missing).expect("missing fixture removal");

        let result = parse_document(&core.collect_media_diagnostic_json(
            &project_path.to_string_lossy(),
        ));
        assert_eq!(result["ok"], true, "collect must succeed: {result}");
        assert_eq!(result["copied"], 2, "{result}");
        assert_eq!(result["missing_count"], 1, "{result}");
        assert_eq!(result["missing"], serde_json::json!([missing_stored]));
        let paths = saved_region_paths(&project_path);
        assert_eq!(paths[0], "Media/take.wav", "first take keeps the plain name: {paths:?}");
        assert_eq!(
            paths[1], "Media/take-1.wav",
            "differing collision must be suffixed, never overwritten: {paths:?}"
        );
        assert_eq!(paths[2], missing_stored, "missing stays referenced verbatim: {paths:?}");
        assert_eq!(
            std::fs::read(project_dir.join("Media").join("take.wav")).expect("take.wav"),
            std::fs::read(&first).expect("first source"),
            "plain name must hold the first source's bytes"
        );
        assert_eq!(
            std::fs::read(project_dir.join("Media").join("take-1.wav"))
                .expect("take-1.wav"),
            std::fs::read(&second_source).expect("second source"),
        );

        let second = parse_document(&core.collect_media_diagnostic_json(
            &project_path.to_string_lossy(),
        ));
        assert_eq!(second["copied"], 0, "rerun must copy nothing: {second}");
        assert_eq!(second["missing_count"], 1, "{second}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn collect_failure_leaves_the_saved_document_unchanged() {
        let root = collect_fixture_dir("failure");
        let project_dir = root.join("proj");
        let external = root.join("external.wav");
        write_constant_wav(&external, 256, 4800);
        let (core, project_path) = seed_saved_project(&project_dir, &[&external]);
        // A regular file where the Media directory must go makes the
        // copy phase fail before any rewrite.
        std::fs::write(project_dir.join("Media"), b"not a directory")
            .expect("blocking Media fixture");
        let before = std::fs::read(&project_path).expect("seeded project bytes");

        let result = parse_document(&core.collect_media_diagnostic_json(
            &project_path.to_string_lossy(),
        ));
        assert_eq!(result["ok"], false, "collect must refuse: {result}");
        assert_eq!(result["code"], "media_dir_unavailable", "{result}");
        assert_eq!(
            std::fs::read(&project_path).expect("project bytes after refusal"),
            before,
            "a failed collect must leave the saved document unchanged"
        );

        let rejected = parse_document(&core.collect_media_diagnostic_json(""));
        assert_eq!(rejected["code"], "invalid_project_path", "{rejected}");
        let absent = parse_document(
            &core.collect_media_diagnostic_json(&root.join("nope.hirari").to_string_lossy()),
        );
        assert_eq!(absent["code"], "project_not_found", "{absent}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn relative_save_survives_move_and_legacy_absolute_still_loads() {
        let root = collect_fixture_dir("move");
        let project_dir = root.join("proj");
        let inside = project_dir.join("audio").join("take.wav");
        let outside = root.join("external.wav");
        write_constant_wav(&inside, 256, 4800);
        write_constant_wav(&outside, -256, 4800);
        let (_core, project_path) = seed_saved_project(&project_dir, &[&inside, &outside]);

        // Save derivation: under-project media is relative, outside
        // media stays absolute.
        let paths = saved_region_paths(&project_path);
        assert_eq!(paths[0], "audio/take.wav", "inside media stored relative: {paths:?}");
        assert!(
            std::path::Path::new(&paths[1]).is_absolute(),
            "outside media stays absolute: {paths:?}"
        );

        // Move the whole project folder; a fresh core loads it from the
        // new location and every clip resolves.
        let moved_dir = root.join("proj-moved");
        std::fs::rename(&project_dir, &moved_dir).expect("project move");
        let moved_path = moved_dir.join("session.hirari");
        let fresh = crate::HirariCore::new_offline().expect("offline core must initialize");
        assert!(
            fresh.load_project(&moved_path.to_string_lossy()),
            "moved project must load with relative media"
        );
        let pool = parse_document(
            &fresh.media_pool_diagnostic_json(&moved_dir.to_string_lossy()),
        );
        assert_eq!(pool["ok"], true, "{pool}");
        let clips = pool["clips"].as_array().expect("pool clips");
        assert_eq!(clips.len(), 2, "{pool}");
        assert!(
            clips
                .iter()
                .all(|clip| clip["exists"] == true),
            "every moved clip must exist: {clips:?}"
        );
        assert!(
            clips
                .iter()
                .any(|clip| clip["path"]
                    .as_str()
                    .is_some_and(|path| path.ends_with("audio/take.wav"))),
            "relative clip resolves into the moved folder: {clips:?}"
        );

        // Legacy documents recorded absolute paths; they keep loading
        // unchanged at the new location too.
        let mut legacy = crate::project::ProjectDocument::load(&moved_path.to_string_lossy())
            .expect("moved document loads");
        legacy.regions[0].path = moved_dir
            .join("audio")
            .join("take.wav")
            .to_string_lossy()
            .into_owned();
        legacy
            .save_atomic(&moved_path.to_string_lossy())
            .expect("legacy absolute document must save");
        let reopened = crate::HirariCore::new_offline().expect("offline core must initialize");
        assert!(
            reopened.load_project(&moved_path.to_string_lossy()),
            "legacy absolute paths must load unchanged"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
