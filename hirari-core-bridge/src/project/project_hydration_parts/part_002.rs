

fn pending_plugin_load_diagnostics() -> &'static std::sync::Mutex<PluginLoadDiagnostics> {
    static PENDING: std::sync::OnceLock<std::sync::Mutex<PluginLoadDiagnostics>> =
        std::sync::OnceLock::new();
    PENDING.get_or_init(|| std::sync::Mutex::new(PluginLoadDiagnostics::default()))
}

fn active_plugin_load_diagnostics() -> &'static std::sync::Mutex<PluginLoadDiagnostics> {
    static ACTIVE: std::sync::OnceLock<std::sync::Mutex<PluginLoadDiagnostics>> =
        std::sync::OnceLock::new();
    ACTIVE.get_or_init(|| std::sync::Mutex::new(PluginLoadDiagnostics::default()))
}

fn lock_diagnostics(
    diagnostics: &'static std::sync::Mutex<PluginLoadDiagnostics>,
) -> std::sync::MutexGuard<'static, PluginLoadDiagnostics> {
    diagnostics
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

static PLACEHOLDER_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Starts a load's diagnostics collection: only entries registered after
/// this point can be committed, so a rolled-back load never displaces the
/// diagnostics of the project it failed to replace.
pub(crate) fn begin_plugin_load_diagnostics(engine_host: usize) {
    let mut pending = lock_diagnostics(pending_plugin_load_diagnostics());
    pending
        .missing
        .retain(|entry| entry.engine_host != engine_host);
    pending
        .changed
        .retain(|entry| entry.engine_host != engine_host);
}

/// Promotes the pending diagnostics of a successful load to the active set
/// consulted by save and by the diagnostic APIs.
pub(crate) fn commit_plugin_load_diagnostics(engine_host: usize) {
    let pending = lock_diagnostics(pending_plugin_load_diagnostics());
    let mut active = lock_diagnostics(active_plugin_load_diagnostics());
    active
        .missing
        .retain(|entry| entry.engine_host != engine_host);
    active
        .changed
        .retain(|entry| entry.engine_host != engine_host);
    let moved_missing: Vec<MissingPluginPlaceholder> = pending
        .missing
        .iter()
        .filter(|entry| entry.engine_host == engine_host)
        .cloned()
        .collect();
    active.missing.extend(moved_missing);
    let moved_changed: Vec<ChangedPlugin> = pending
        .changed
        .iter()
        .filter(|entry| entry.engine_host == engine_host)
        .cloned()
        .collect();
    active.changed.extend(moved_changed);
}

/// Records one missing slot in the pending set and returns the synthetic
/// placeholder path to insert into the chain.
pub(crate) fn register_missing_plugin_placeholder(mut entry: MissingPluginPlaceholder) -> String {
    let sequence = PLACEHOLDER_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    entry.placeholder_path = format!("{MISSING_PLUGIN_PLACEHOLDER_PREFIX}{sequence}");
    let placeholder_path = entry.placeholder_path.clone();
    let mut pending = lock_diagnostics(pending_plugin_load_diagnostics());
    pending.missing.retain(|existing| {
        !(existing.engine_host == entry.engine_host
            && existing.track_id == entry.track_id
            && existing.slot == entry.slot)
    });
    pending.missing.push(entry);
    placeholder_path
}

pub(crate) fn remove_pending_missing_plugin_placeholder(
    engine_host: usize,
    track_id: u32,
    slot: u32,
) {
    let mut pending = lock_diagnostics(pending_plugin_load_diagnostics());
    pending.missing.retain(|entry| {
        !(entry.engine_host == engine_host && entry.track_id == track_id && entry.slot == slot)
    });
}

pub(crate) fn register_changed_plugin(entry: ChangedPlugin) {
    let mut pending = lock_diagnostics(pending_plugin_load_diagnostics());
    pending.changed.retain(|existing| {
        !(existing.engine_host == entry.engine_host
            && existing.track_id == entry.track_id
            && existing.slot == entry.slot)
    });
    pending.changed.push(entry);
}

/// Active missing slots for one engine, in registration (slot) order.
pub(crate) fn active_missing_plugin_placeholders(
    engine_host: usize,
) -> Vec<MissingPluginPlaceholder> {
    lock_diagnostics(active_plugin_load_diagnostics())
        .missing
        .iter()
        .filter(|entry| entry.engine_host == engine_host)
        .cloned()
        .collect()
}

/// Active changed plugins for one engine, in registration (slot) order.
pub(crate) fn active_changed_plugins(engine_host: usize) -> Vec<ChangedPlugin> {
    lock_diagnostics(active_plugin_load_diagnostics())
        .changed
        .iter()
        .filter(|entry| entry.engine_host == engine_host)
        .cloned()
        .collect()
}

/// The active placeholder record for a live-chain path, if any. Keyed by
/// the globally unique synthetic path, so save-time derivation needs no
/// engine handle.
pub(crate) fn missing_plugin_placeholder_for_path(
    placeholder_path: &str,
) -> Option<MissingPluginPlaceholder> {
    if !placeholder_path.starts_with(MISSING_PLUGIN_PLACEHOLDER_PREFIX) {
        return None;
    }
    lock_diagnostics(active_plugin_load_diagnostics())
        .missing
        .iter()
        .find(|entry| entry.placeholder_path == placeholder_path)
        .cloned()
}

/// The active placeholder record for a saved slot identity (native track,
/// slot, stored path). Save derivation uses this after the track overlay
/// has already replaced the synthetic marker path with the stored one.
pub(crate) fn missing_plugin_placeholder_for_stored_slot(
    track_id: u32,
    slot: u32,
    stored_path: &str,
) -> Option<MissingPluginPlaceholder> {
    lock_diagnostics(active_plugin_load_diagnostics())
        .missing
        .iter()
        .find(|entry| {
            entry.track_id == track_id && entry.slot == slot && entry.stored_path == stored_path
        })
        .cloned()
}

/// Drops one committed missing record (a successful relink consumed it).
pub(crate) fn remove_active_missing_plugin_placeholder(
    engine_host: usize,
    track_id: u32,
    slot: u32,
) -> Option<MissingPluginPlaceholder> {
    let mut active = lock_diagnostics(active_plugin_load_diagnostics());
    let index = active.missing.iter().position(|entry| {
        entry.engine_host == engine_host && entry.track_id == track_id && entry.slot == slot
    })?;
    Some(active.missing.remove(index))
}

#[cfg(test)]
mod canonical_media_path_tests {
    use super::*;

    fn fixture_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-canonical-media-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("canonical media fixture dir");
        dir
    }

    #[test]
    fn relativizes_paths_under_the_project_dir_only() {
        let root = fixture_dir("relativize");
        let project_dir = root.join("proj");
        let audio_dir = project_dir.join("audio");
        std::fs::create_dir_all(&audio_dir).expect("audio fixture dir");
        let inside = audio_dir.join("take.wav");
        std::fs::write(&inside, b"inside").expect("inside fixture");
        let outside_dir = root.join("elsewhere");
        std::fs::create_dir_all(&outside_dir).expect("outside fixture dir");
        let outside = outside_dir.join("external.wav");
        std::fs::write(&outside, b"outside").expect("outside fixture");

        // Under the project dir: stored relative, with `/` separators.
        let stored = canonical_media_path(&inside.to_string_lossy(), Some(&project_dir));
        assert_eq!(
            stored, "audio/take.wav",
            "under-project media must relativize"
        );

        // Already-relative input under the project dir stays the same
        // relative form (idempotent second save).
        let stored_again = canonical_media_path(&stored, Some(&project_dir));
        assert_eq!(stored_again, stored, "relativizing must be idempotent");

        // Outside the project dir: canonical absolute, never relative.
        let stored_outside = canonical_media_path(&outside.to_string_lossy(), Some(&project_dir));
        assert!(
            std::path::Path::new(&stored_outside).is_absolute(),
            "outside-project media must stay absolute: {stored_outside}"
        );
        assert_eq!(
            std::fs::canonicalize(&stored_outside).expect("outside target canonicalizes"),
            std::fs::canonicalize(&outside).expect("outside fixture canonicalizes"),
        );

        // Unreachable paths keep their literal form so a save never
        // invents a path.
        let missing = project_dir.join("audio").join("gone.wav");
        let missing_text = missing.to_string_lossy().into_owned();
        assert_eq!(
            canonical_media_path(&missing_text, Some(&project_dir)),
            missing_text,
            "missing media must keep its literal path"
        );

        // Escaping relative paths stay literal so validation refuses them.
        assert_eq!(
            canonical_media_path("../outside.wav", Some(&project_dir)),
            "../outside.wav",
            "escaping relative paths must not be laundered into absolute ones"
        );

        // Load resolution mirrors the relativized form: relative joins
        // the project dir, absolute is used as-is.
        assert_eq!(
            resolve_media_path("audio/take.wav", Some(&project_dir)),
            project_dir.join("audio").join("take.wav"),
        );
        assert_eq!(
            resolve_media_path(&outside.to_string_lossy(), Some(&project_dir)),
            outside,
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn from_layout_json_for_project_relativizes_under_project_paths() {
        let root = fixture_dir("layout-for-project");
        let project_dir = root.join("proj");
        let inside = project_dir.join("audio").join("take.wav");
        std::fs::create_dir_all(inside.parent().expect("audio parent")).expect("audio fixture dir");
        std::fs::write(&inside, b"inside").expect("inside fixture");
        let layout = format!(
            r#"[{{"id":7,"name":"Keys","regions":[{{"id":3,"name":"Take","start":0,"len":2048,"path":{}}}]}}]"#,
            serde_json::Value::String(inside.to_string_lossy().into_owned())
        );
        let project_path = project_dir.join("session.hirari");

        let portable = ProjectDocument::from_layout_json_for_project(
            "Demo",
            120.0,
            48_000.0,
            &layout,
            &project_path,
        )
        .expect("layout for project must build");
        assert_eq!(
            portable.regions[0].path, "audio/take.wav",
            "project-known derivation must store relative paths"
        );

        // The project-less derivation keeps the layout's path verbatim.
        let plain = ProjectDocument::from_layout_json("Demo", 120.0, 48_000.0, &layout)
            .expect("plain layout must build");
        assert_eq!(plain.regions[0].path, inside.to_string_lossy().into_owned());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn without_project_dir_only_canonicalizes_reachable_paths() {
        let root = fixture_dir("no-project");
        let file = root.join("take.wav");
        std::fs::write(&file, b"data").expect("fixture");
        let stored = canonical_media_path(&file.to_string_lossy(), None);
        assert_eq!(
            std::fs::canonicalize(&stored).expect("stored path canonicalizes"),
            std::fs::canonicalize(&file).expect("fixture canonicalizes"),
            "no-project canonicalization must name the same file"
        );
        let missing = root.join("gone.wav");
        let missing_text = missing.to_string_lossy().into_owned();
        assert_eq!(canonical_media_path(&missing_text, None), missing_text);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn frozen_layout_json(frozen_path: &str, total_samples: u64) -> String {
        format!(
            r#"[{{"id":7,"name":"Keys","frozen":true,"frozen_total_samples":{total_samples},"frozen_sample_rate":48000,"frozen_path":{}}}]"#,
            serde_json::Value::String(frozen_path.to_owned())
        )
    }

    /// Runs a hydration attempt on a side thread so a regression that
    /// blocks inside the cache read fails the `recv_timeout` bound
    /// instead of hanging the whole test binary.
    fn hydrate_with_timeout(layout_json: String) -> Result<ProjectDocument> {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(
                ProjectDocument::from_layout_json("Demo", 120.0, 48_000.0, &layout_json)
                    .map_err(|error| error.to_string()),
            );
        });
        match receiver.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(Ok(document)) => Ok(document),
            Ok(Err(message)) => Err(anyhow::anyhow!(message)),
            Err(error) => panic!("frozen hydration did not finish promptly: {error}"),
        }
    }

    #[test]
    fn frozen_path_at_a_device_node_is_refused_before_any_read() {
        // `/dev/zero` streams forever: the pre-read regular-file gate
        // must reject it (on platforms without the node the metadata
        // lookup fails first — either way hydration errors promptly
        // instead of allocating without bound).
        let layout = frozen_layout_json("/dev/zero", 48_000);
        let error = hydrate_with_timeout(layout)
            .expect_err("a device node must not hydrate as a frozen cache");
        let message = error.to_string();
        assert!(
            message.contains("frozen audio cache"),
            "refusal must name the frozen cache: {message}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn frozen_path_at_a_fifo_is_refused_without_blocking() {
        let root = fixture_dir("frozen-fifo");
        let fifo = root.join("frozen.wav");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo must run");
        assert!(status.success(), "mkfifo fixture must be created");
        let layout = frozen_layout_json(&fifo.to_string_lossy(), 48_000);
        let error =
            hydrate_with_timeout(layout).expect_err("a FIFO must not hydrate as a frozen cache");
        assert!(
            error.to_string().contains("not a regular file"),
            "FIFO refusal must come from the regular-file gate: {error}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn frozen_path_to_an_oversized_sparse_file_is_refused_from_metadata() {
        let root = fixture_dir("frozen-oversized");
        let cache = root.join("frozen.wav");
        // Claimed payload is 8 samples (64 bytes) + the 1 MiB header
        // allowance; a sparse file past that bound is refused from its
        // metadata length without being read.
        let file = std::fs::File::create(&cache).expect("cache fixture");
        file.set_len(2 * 1024 * 1024).expect("sparse cache fixture");
        drop(file);
        let layout = frozen_layout_json(&cache.to_string_lossy(), 8);
        let error =
            hydrate_with_timeout(layout).expect_err("an oversized frozen cache must be refused");
        assert!(
            error.to_string().contains("size budget"),
            "oversized refusal must come from the byte budget: {error}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn frozen_claim_past_the_sample_cap_is_refused_before_the_read() {
        let root = fixture_dir("frozen-claim");
        let cache = root.join("frozen.wav");
        std::fs::write(&cache, b"tiny").expect("cache fixture");
        let layout = frozen_layout_json(&cache.to_string_lossy(), MAX_FREEZE_SAMPLES + 1);
        let error =
            hydrate_with_timeout(layout).expect_err("an over-cap frozen claim must be refused");
        assert!(
            error
                .to_string()
                .contains("frozen audio metadata is invalid"),
            "over-cap refusal must name the metadata: {error}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn frozen_path_through_a_symlink_to_a_regular_file_hydrates() {
        // A final-component symlink to a regular cache (a symlink farm
        // over a shared cache directory) is accepted: the open follows
        // the link and the `fstat` on the opened fd validates the
        // target, so the streamed checksum covers the target bytes.
        let root = fixture_dir("frozen-symlink");
        let target = root.join("real.wav");
        let content = b"freeze-bytes";
        std::fs::write(&target, content).expect("cache fixture");
        let link = root.join("frozen.wav");
        std::os::unix::fs::symlink(&target, &link).expect("symlink fixture");
        let layout = frozen_layout_json(&link.to_string_lossy(), 8);
        let document =
            hydrate_with_timeout(layout).expect("a symlink to a regular frozen cache must hydrate");
        assert_eq!(document.freeze_artifacts.len(), 1);
        assert_eq!(
            document.freeze_artifacts[0].content_checksum,
            crate::persistence::PersistenceOrchestrator::calculate_checksum(content),
            "symlinked cache checksum must cover the target bytes"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn frozen_path_through_a_symlink_to_a_fifo_is_refused_without_blocking() {
        let root = fixture_dir("frozen-symlink-fifo");
        let target = root.join("real.wav");
        let status = std::process::Command::new("mkfifo")
            .arg(&target)
            .status()
            .expect("mkfifo must run");
        assert!(status.success(), "mkfifo fixture must be created");
        let link = root.join("frozen.wav");
        std::os::unix::fs::symlink(&target, &link).expect("symlink fixture");
        let layout = frozen_layout_json(&link.to_string_lossy(), 48_000);
        let error = hydrate_with_timeout(layout)
            .expect_err("a symlink to a FIFO must not hydrate as a frozen cache");
        assert!(
            error.to_string().contains("not a regular file"),
            "symlink-to-FIFO refusal must come from the regular-file gate: {error}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn regular_frozen_cache_hydrates_with_the_whole_file_checksum() {
        let root = fixture_dir("frozen-regular");
        let cache = root.join("frozen.wav");
        let content = b"freeze-bytes";
        std::fs::write(&cache, content).expect("cache fixture");
        let layout = frozen_layout_json(&cache.to_string_lossy(), 8);
        let document = hydrate_with_timeout(layout).expect("regular cache must hydrate");
        assert_eq!(document.freeze_artifacts.len(), 1);
        assert_eq!(
            document.freeze_artifacts[0].content_checksum,
            crate::persistence::PersistenceOrchestrator::calculate_checksum(content),
            "streamed checksum must match the whole-buffer checksum"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
