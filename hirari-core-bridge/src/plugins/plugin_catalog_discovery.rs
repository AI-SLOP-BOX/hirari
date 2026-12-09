/// One effective scan root with the source that contributed it
/// (`"default"`, `"env"`, or `"persisted"`; first source wins on
/// duplicates). Surfaced read-only by the Plugin Manager so the user
/// can see the full root list the scan actually walks, not only the
/// persisted extras they can edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveScanRoot {
    pub path: PathBuf,
    pub source: String,
}

/// One scan failure from the most recent completed scan: a root or
/// folder that could not be read, a directory entry that could not be
/// read, or a plugin-shaped candidate whose binary identity could not
/// be computed (unreadable or empty). Missing roots are *not*
/// failures (the platform defaults normally do not all exist).
/// `reason` is the `io::Error` display for filesystem errors, or a
/// fixed description for identity failures.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ScanFailure {
    pub path: String,
    pub reason: String,
}

/// Cap on recorded scan-failure entries: a pathological tree must not
/// grow the snapshot without bound. The skipped count still counts
/// every skipped candidate; only this listing is capped.
const MAX_SCAN_FAILURE_ENTRIES: usize = 64;

fn push_scan_failure(failures: &mut Vec<ScanFailure>, path: &std::path::Path, reason: &str) {
    let failure = ScanFailure {
        path: path.to_string_lossy().into_owned(),
        reason: reason.to_owned(),
    };
    if failures.len() < MAX_SCAN_FAILURE_ENTRIES && !failures.contains(&failure) {
        failures.push(failure);
    }
}

/// Process-wide failures of the most recent completed scan, replaced
/// wholesale by each scan (like the manager registry's per-scan
/// recording). Read by [`registry_snapshot_value`] so diagnostics can
/// surface why roots/candidates contributed nothing instead of
/// silently swallowing traversal errors.
fn last_scan_failures_store() -> &'static Mutex<Vec<ScanFailure>> {
    static FAILURES: OnceLock<Mutex<Vec<ScanFailure>>> = OnceLock::new();
    FAILURES.get_or_init(|| Mutex::new(Vec::new()))
}

fn record_last_scan_failures(failures: &[ScanFailure]) {
    if let Ok(mut store) = last_scan_failures_store().lock() {
        *store = failures.to_vec();
    }
}

/// Failures recorded by the most recent completed scan in this
/// process (empty until the first scan completes).
pub fn last_scan_failures() -> Vec<ScanFailure> {
    last_scan_failures_store()
        .lock()
        .map(|store| store.clone())
        .unwrap_or_default()
}

/// Scan-root precedence, in order: platform defaults, then
/// `HIRARI_PLUGIN_PATHS`, then the Plugin Manager's persisted extra
/// folders. The env var has always *extended* the defaults (never
/// replaced them) via `split_paths`; persisted folders extend after
/// env, so env-provided roots keep winning the catalog-id dedupe in
/// [`scan_with_skipped_count`] on ties. Exact duplicates collapse to
/// their first occurrence so a folder listed twice is walked once.
fn effective_scan_roots_with(
    defaults: Vec<PathBuf>,
    env_paths: &[PathBuf],
    persisted_paths: &[PathBuf],
) -> Vec<EffectiveScanRoot> {
    let mut result: Vec<EffectiveScanRoot> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    let extend = |result: &mut Vec<EffectiveScanRoot>,
                  seen: &mut Vec<PathBuf>,
                  paths: Vec<PathBuf>,
                  source: &str| {
        for path in paths {
            if !seen.contains(&path) {
                seen.push(path.clone());
                result.push(EffectiveScanRoot {
                    path,
                    source: source.to_owned(),
                });
            }
        }
    };
    extend(&mut result, &mut seen, defaults, "default");
    extend(
        &mut result,
        &mut seen,
        env_paths.iter().cloned().collect(),
        "env",
    );
    extend(
        &mut result,
        &mut seen,
        persisted_paths.iter().cloned().collect(),
        "persisted",
    );
    result
}

fn roots_with_extras(
    defaults: Vec<PathBuf>,
    env_paths: &[PathBuf],
    persisted_paths: &[PathBuf],
) -> Vec<PathBuf> {
    effective_scan_roots_with(defaults, env_paths, persisted_paths)
        .into_iter()
        .map(|root| root.path)
        .collect()
}

/// Which platform's default scan roots apply. Kept symbolic (rather
/// than cfg-gating the composition itself) so the per-OS lists are
/// pure-function testable on any host with injected directories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScanRootPlatform {
    MacOs,
    Linux,
    Windows,
    Unsupported,
}

fn current_scan_root_platform() -> ScanRootPlatform {
    if cfg!(target_os = "macos") {
        ScanRootPlatform::MacOs
    } else if cfg!(target_os = "windows") {
        ScanRootPlatform::Windows
    } else if cfg!(target_os = "linux") {
        ScanRootPlatform::Linux
    } else {
        ScanRootPlatform::Unsupported
    }
}

/// Directories the platform defaults are built from, injected so the
/// composition is a pure function of its inputs in tests.
#[derive(Clone, Copy, Debug, Default)]
struct ScanRootDirs<'a> {
    home: Option<&'a std::path::Path>,
    program_files: Option<&'a std::path::Path>,
    common_program_files: Option<&'a std::path::Path>,
    appdata: Option<&'a std::path::Path>,
}

/// Platform default scan roots for `platform`, built only from the
/// injected directories (a missing directory contributes no user
/// roots; the absolute system roots always list, existing or not —
/// missing roots are not scan failures).
///
/// - macOS (unchanged): `/Library/Audio/Plug-Ins/{CLAP,VST3,Components}`
///   then `~/Library/Audio/Plug-Ins/{CLAP,VST3,Components}`.
/// - Linux: `~/.vst3`, `~/.clap`, `/usr/lib/vst3`, `/usr/lib/clap`,
///   `/usr/local/lib/vst3`, `/usr/local/lib/clap`.
/// - Windows: `%ProgramFiles%\Steinberg\VST3`, `%CommonProgramFiles%\VST3`,
///   `%CommonProgramFiles%\CLAP`, `%APPDATA%\VST3`.
/// - Anything else: no defaults (env and persisted folders still apply).
fn platform_default_scan_roots_for(
    platform: ScanRootPlatform,
    dirs: ScanRootDirs<'_>,
) -> Vec<PathBuf> {
    match platform {
        ScanRootPlatform::MacOs => {
            let mut defaults = vec![
                PathBuf::from("/Library/Audio/Plug-Ins/CLAP"),
                PathBuf::from("/Library/Audio/Plug-Ins/VST3"),
                PathBuf::from("/Library/Audio/Plug-Ins/Components"),
            ];
            if let Some(home) = dirs.home {
                defaults.extend([
                    home.join("Library/Audio/Plug-Ins/CLAP"),
                    home.join("Library/Audio/Plug-Ins/VST3"),
                    home.join("Library/Audio/Plug-Ins/Components"),
                ]);
            }
            defaults
        }
        ScanRootPlatform::Linux => {
            let mut defaults = Vec::new();
            if let Some(home) = dirs.home {
                defaults.push(home.join(".vst3"));
                defaults.push(home.join(".clap"));
            }
            defaults.extend([
                PathBuf::from("/usr/lib/vst3"),
                PathBuf::from("/usr/lib/clap"),
                PathBuf::from("/usr/local/lib/vst3"),
                PathBuf::from("/usr/local/lib/clap"),
            ]);
            defaults
        }
        ScanRootPlatform::Windows => {
            let mut defaults = Vec::new();
            if let Some(program_files) = dirs.program_files {
                defaults.push(program_files.join("Steinberg").join("VST3"));
            }
            if let Some(common) = dirs.common_program_files {
                defaults.push(common.join("VST3"));
                defaults.push(common.join("CLAP"));
            }
            if let Some(appdata) = dirs.appdata {
                defaults.push(appdata.join("VST3"));
            }
            defaults
        }
        ScanRootPlatform::Unsupported => Vec::new(),
    }
}

fn platform_default_scan_roots() -> Vec<PathBuf> {
    let dir = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let home = dir("HOME");
    let program_files = dir("ProgramFiles");
    let common_program_files = dir("CommonProgramFiles");
    let appdata = dir("APPDATA");
    platform_default_scan_roots_for(
        current_scan_root_platform(),
        ScanRootDirs {
            home: home.as_deref(),
            program_files: program_files.as_deref(),
            common_program_files: common_program_files.as_deref(),
            appdata: appdata.as_deref(),
        },
    )
}

fn hirari_plugin_paths_env() -> Vec<PathBuf> {
    // Allow installations outside the platform defaults (portable plugin
    // folders, per-project tools, CI fixtures, and user-managed bundles)
    // without recompiling Hirari. `split_paths` uses the native path-list
    // separator and therefore works on macOS, Linux, and Windows.
    std::env::var_os("HIRARI_PLUGIN_PATHS")
        .map(|extra| std::env::split_paths(&extra).collect::<Vec<_>>())
        .unwrap_or_default()
}

/// The effective scan roots right now: platform defaults, then
/// `HIRARI_PLUGIN_PATHS`, then the persisted Plugin Manager folders,
/// deduplicated with the first source winning. Read fresh on every
/// call (env + the small persisted preferences file), matching the
/// Plugin Manager's paint-time persisted read.
pub fn effective_scan_roots() -> Vec<EffectiveScanRoot> {
    effective_scan_roots_with(
        platform_default_scan_roots(),
        &hirari_plugin_paths_env(),
        &persisted_plugin_scan_paths(),
    )
}

/// The settings document the UI persists scan folders into
/// (`ui_shared::preferences`): `$HIRARI_CONFIG_DIR`, then
/// `$XDG_CONFIG_HOME`, then `$APPDATA`, then `$HOME/.config`, each with
/// `hirari-ui/project-path.json` appended. Mirrored here because the
/// core bridge must not depend on the UI crate; read fresh on every
/// scan so an editor add/remove takes effect on the next rescan.
fn hirari_ui_config_dir() -> Option<PathBuf> {
    let config = std::env::var_os("HIRARI_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| {
            std::env::var_os("APPDATA").map(PathBuf::from).or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
            })
        })?;
    Some(config.join("hirari-ui"))
}

fn persisted_scan_paths_file() -> Option<PathBuf> {
    hirari_ui_config_dir().map(|dir| dir.join("project-path.json"))
}

/// Persisted plugin binary-identity cache, a sibling of the scan-paths
/// preferences file (`hirari-ui/plugin-identity-cache.json`, resolved by
/// exactly the same config-dir chain). `HIRARI_PLUGIN_IDENTITY_CACHE_FILE`
/// overrides the location (mirroring the quarantine/favorites file
/// overrides); an empty value disables persistence (scans then hash
/// without a cross-scan cache, never failing because of it).
fn plugin_identity_cache_file() -> Option<PathBuf> {
    if let Some(override_path) = std::env::var_os("HIRARI_PLUGIN_IDENTITY_CACHE_FILE") {
        if override_path.is_empty() {
            return None;
        }
        return Some(PathBuf::from(override_path));
    }
    hirari_ui_config_dir().map(|dir| dir.join("plugin-identity-cache.json"))
}

fn persisted_plugin_scan_paths_from_json(text: &str) -> Vec<PathBuf> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let Some(entries) = value
        .get("plugin_scan_paths")
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let Some(entry) = entry.as_str() else {
            continue;
        };
        let entry = entry.trim();
        if entry.is_empty() || entry.len() > 4096 || entry.contains('\0') {
            continue;
        }
        let path = PathBuf::from(entry);
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

fn persisted_plugin_scan_paths() -> Vec<PathBuf> {
    let Some(file) = persisted_scan_paths_file() else {
        return Vec::new();
    };
    match std::fs::read_to_string(file) {
        Ok(text) => persisted_plugin_scan_paths_from_json(&text),
        Err(_) => Vec::new(),
    }
}

fn roots() -> Vec<PathBuf> {
    effective_scan_roots()
        .into_iter()
        .map(|root| root.path)
        .collect()
}

fn format_for(path: &std::path::Path) -> Option<&'static str> {
    match crate::plugin_admission::classify_format(path)? {
        "CLAP" => Some("clap"),
        "VST3" => Some("vst3"),
        "AU" => Some("au"),
        _ => None,
    }
}

fn canonical(path: PathBuf) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok()
}

fn collect_candidates(
    root: &std::path::Path,
    candidates: &mut Vec<PathBuf>,
    failures: &mut Vec<ScanFailure>,
) {
    if !crate::plugin_admission::safe_candidate(root, "") {
        // Missing paths are not failures (platform defaults normally
        // do not all exist); a present-but-uninspectable path is.
        if root.symlink_metadata().is_err() {
            if let Err(error) = std::fs::symlink_metadata(root) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    push_scan_failure(failures, root, &error.to_string());
                }
            }
        }
        return;
    }
    let metadata = match std::fs::symlink_metadata(root) {
        Ok(metadata) => metadata,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                push_scan_failure(failures, root, &error.to_string());
            }
            return;
        }
    };
    if !metadata.is_dir() {
        if format_for(root).is_some() {
            candidates.push(root.to_path_buf());
        }
        return;
    }
    // A plugin bundle is itself a directory. Do not descend into it: its
    // implementation files can carry misleading extensions and scanning
    // them would create duplicate catalog entries. Only recurse through
    // ordinary user-created folders.
    if format_for(root).is_some() {
        candidates.push(root.to_path_buf());
        return;
    }
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                push_scan_failure(failures, root, &error.to_string());
            }
            return;
        }
    };
    for entry in entries {
        match entry {
            Ok(entry) => collect_candidates(&entry.path(), candidates, failures),
            Err(error) => push_scan_failure(failures, root, &error.to_string()),
        }
    }
}

/// Metadata-only fingerprint of one plugin bundle (or single-file
/// candidate): everything `binary_identity` frames into its SHA-256
/// except the file bytes — sorted per-file `(relpath, size, mtime_ns)`
/// tuples hashed together, plus the aggregates they imply.
///
/// Key choice, mirroring `audio_import_cache::FileIdentity` (`size` +
/// full-precision `modified: SystemTime`, exact equality, no entry at
/// all when no modification time is available): a hit requires every
/// stored field to equal the current metadata — total size, file
/// count, max mtime, and the per-file fingerprint. The fingerprint
/// matters beyond the import-cache aggregate precedent: with only
/// `(total_size, max_mtime, file_count)` a same-size rewrite of a
/// bundle file that is not the newest would be invisible, and the
/// bundle *directory* mtime alone says nothing about files inside it.
/// Per-file mtimes cover content changes without any file reads.
///
/// Honest heuristic limit: this is still an mtime-keyed cache, exactly
/// like the import cache. Content rewritten at the same per-file sizes
/// with every mtime restored to the stored values (timestamp-restoring
/// extractors, deliberate `utime`) yields the stale stored hash until
/// a forced rescan or any metadata change. The rescan diagnostic
/// passes `force_rehash`, and the security-sensitive direct callers
/// (`binary_hash_for_path`, quarantine admission) never use this
/// cache at all.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PluginBundleMetadata {
    total_size: u64,
    file_count: u64,
    max_mtime_ns: u64,
    /// SHA-256 (hex) over sorted `(relpath \0 size_le mtime_ns_le \0)`
    /// per file — see [`bundle_metadata`].
    metadata_fingerprint: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PluginIdentityCacheEntry {
    binary_hash: String,
    binary_bytes: u64,
    modified_unix_seconds: u64,
    #[serde(flatten)]
    metadata: PluginBundleMetadata,
}

impl PluginIdentityCacheEntry {
    /// A hit must reproduce *every* stored field from current
    /// metadata; a hand-edited or partially stale entry is a miss,
    /// never a wrong hash.
    fn matches(&self, current: &PluginBundleMetadata) -> bool {
        valid_identity_hash(&self.binary_hash)
            && self.binary_bytes == current.total_size
            && self.modified_unix_seconds == current.max_mtime_ns / 1_000_000_000
            && self.metadata == *current
    }
}

const PLUGIN_IDENTITY_CACHE_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PluginIdentityCacheDocument {
    version: u32,
    entries: BTreeMap<String, PluginIdentityCacheEntry>,
}

type PluginIdentityCache = BTreeMap<String, PluginIdentityCacheEntry>;

fn valid_identity_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Metadata fingerprint of `path` from `stat` only (no file contents
/// are read). Uses the same file collection as `binary_identity` so
/// the fingerprint covers exactly the files the hash frames. `None`
/// when the bundle is empty or any file's size/mtime cannot be
/// represented (missing, pre-epoch, or past u64-nanosecond range) —
/// such a bundle is simply never cached, mirroring the import
/// cache's no-mtime-no-entry rule.
fn bundle_metadata(path: &std::path::Path) -> Option<PluginBundleMetadata> {
    let mut files = Vec::new();
    collect_files(path, path, &mut files);
    if files.is_empty() {
        return None;
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = Sha256::new();
    hasher.update(b"hirari-plugin-bundle-metadata-v1\0");
    let mut total_size = 0u64;
    let mut max_mtime_ns = 0u64;
    for (relative, file) in &files {
        let metadata = std::fs::metadata(file).ok()?;
        if !metadata.is_file() {
            return None;
        }
        let modified = metadata.modified().ok()?;
        let mtime_ns = u64::try_from(
            modified
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_nanos(),
        )
        .ok()?;
        total_size = total_size.checked_add(metadata.len())?;
        max_mtime_ns = max_mtime_ns.max(mtime_ns);
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        hasher.update(metadata.len().to_le_bytes());
        hasher.update(mtime_ns.to_le_bytes());
        hasher.update([0]);
    }
    let metadata_fingerprint = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Some(PluginBundleMetadata {
        total_size,
        file_count: files.len() as u64,
        max_mtime_ns,
        metadata_fingerprint,
    })
}

/// Load the persisted identity cache. Anything unreadable, corrupt,
/// of a different schema version, or with individually invalid
/// entries degrades to (entries from) an empty cache — never an
/// error, so a damaged cache file can only cost a rehash.
fn load_plugin_identity_cache_from(
    path: &std::path::Path,
) -> PluginIdentityCache {
    let Ok(text) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    let Ok(document) = serde_json::from_str::<PluginIdentityCacheDocument>(&text) else {
        return BTreeMap::new();
    };
    if document.version != PLUGIN_IDENTITY_CACHE_VERSION {
        return BTreeMap::new();
    }
    document
        .entries
        .into_iter()
        .filter(|(key, entry)| {
            !key.is_empty()
                && !key.contains('\0')
                && valid_identity_hash(&entry.binary_hash)
                && valid_identity_hash(&entry.metadata.metadata_fingerprint)
        })
        .collect()
}

fn load_plugin_identity_cache(cache_file: Option<&std::path::Path>) -> PluginIdentityCache {
    cache_file.map_or_else(BTreeMap::new, load_plugin_identity_cache_from)
}

/// Drop entries whose candidate path was not seen in this scan, so
/// the persisted cache only ever describes existing candidates.
fn prune_plugin_identity_cache(
    cache: &mut PluginIdentityCache,
    seen_candidate_paths: &HashSet<String>,
) {
    cache.retain(|path, _| seen_candidate_paths.contains(path));
}

/// Atomic persist (temp file + fsync + rename + parent-dir fsync,
/// the `ui_shared::preferences::merge_key` / `persist_sorted_plugin_ids`
/// idiom), replaced wholesale by each scan. Callers treat any error
/// as "no cache this time".
fn save_plugin_identity_cache_to(
    path: &std::path::Path,
    cache: &PluginIdentityCache,
) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid identity cache path")
    })?;
    std::fs::create_dir_all(parent)?;
    let document = PluginIdentityCacheDocument {
        version: PLUGIN_IDENTITY_CACHE_VERSION,
        entries: cache.clone(),
    };
    let serialized = serde_json::to_vec(&document).map_err(std::io::Error::other)?;
    let nonce = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    static TEMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".plugin-identity-cache-{}-{nonce}-{seq}.tmp",
        std::process::id()
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(&serialized)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)?;
        #[cfg(unix)]
        std::fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Cache-aware `binary_identity`: on a metadata hit the stored hash
/// is returned without reading any bundle contents; on a miss (or
/// when `force_rehash`, the rescan path) the hash is computed and
/// stored — but only when the metadata after hashing still equals
/// the metadata before it, so a bundle replaced mid-hash cannot
/// acquire a fingerprint that describes different bytes than the
/// hash. Failed/empty identities are returned unstored, exactly as
/// `binary_identity` reports them.
fn binary_identity_with_cache(
    path: &std::path::Path,
    cache: &mut PluginIdentityCache,
    force_rehash: bool,
) -> (String, u64, u64) {
    let key = path.to_string_lossy().into_owned();
    let metadata_before = bundle_metadata(path);
    if !force_rehash {
        if let (Some(current), Some(entry)) = (&metadata_before, cache.get(&key)) {
            if entry.matches(current) {
                return (
                    entry.binary_hash.clone(),
                    entry.binary_bytes,
                    entry.modified_unix_seconds,
                );
            }
        }
    }
    let (hash, bytes, modified_unix_seconds) = binary_identity(path);
    if !hash.is_empty() && bytes > 0 {
        if let (Some(before), Some(after)) = (&metadata_before, bundle_metadata(path)) {
            if &after == before && bytes == before.total_size {
                cache.insert(
                    key,
                    PluginIdentityCacheEntry {
                        binary_hash: hash.clone(),
                        binary_bytes: bytes,
                        modified_unix_seconds,
                        metadata: before.clone(),
                    },
                );
            }
        }
    }
    (hash, bytes, modified_unix_seconds)
}

fn binary_identity(path: &std::path::Path) -> (String, u64, u64) {
    let mut files = Vec::new();
    collect_files(path, path, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = Sha256::new();
    let mut bytes_total = 0u64;
    let mut newest = 0u64;
    for (relative, file) in files {
        let Ok(mut input) = std::fs::File::open(&file) else {
            return (String::new(), 0, newest);
        };
        let Ok(metadata) = input.metadata() else {
            return (String::new(), 0, newest);
        };
        let file_bytes = metadata.len();
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |duration| duration.as_secs());

        hasher.update(relative.as_bytes());
        hasher.update([0]);
        hasher.update(file_bytes.to_le_bytes());
        let mut read_bytes = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let count = match std::io::Read::read(&mut input, &mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(_) => return (String::new(), 0, newest),
            };
            read_bytes = read_bytes.saturating_add(count as u64);
            hasher.update(&buffer[..count]);
        }
        // The size is part of the hash framing. If a plugin is replaced or
        // modified while scanning, discard the partial identity rather than
        // recording a fingerprint for a byte sequence with the wrong length.
        if read_bytes != file_bytes {
            return (String::new(), 0, newest);
        }
        bytes_total = bytes_total.saturating_add(read_bytes);
        newest = newest.max(modified);
    }
    let hash = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    (hash, bytes_total, newest)
}

/// Control-plane fingerprint used when a plugin instance is serialized into
/// a project. Missing plugins intentionally return `None`; an absent binary
/// must be represented as unavailable, not as the hash of an empty file.
pub fn binary_hash_for_path(path: &str) -> Option<String> {
    let path = std::path::Path::new(path);
    if !path.exists() {
        return None;
    }
    let (hash, bytes, _) = binary_identity(path);
    (bytes > 0).then_some(hash)
}

fn collect_files(
    root: &std::path::Path,
    path: &std::path::Path,
    files: &mut Vec<(String, PathBuf)>,
) {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if metadata.is_file() {
        let relative = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned();
        files.push((relative, path.to_path_buf()));
        return;
    }
    if !metadata.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        collect_files(root, &entry.path(), files);
    }
}

#[derive(Clone, Copy, Serialize)]
struct WorkerCapabilities {
    clap: bool,
    au: bool,
    vst3: bool,
}

fn worker_capabilities() -> WorkerCapabilities {
    let mut candidates = Vec::new();
    if let Some(configured) = std::env::var_os("HIRARI_PLUGIN_HOST_BIN") {
        candidates.push(PathBuf::from(configured));
    }
    candidates.extend([
        PathBuf::from("build-tools/hirari-plugin-host-worker"),
        PathBuf::from("/usr/local/bin/hirari-plugin-host-worker"),
    ]);
    // Match the native host's packaged-app lookup. Without this, the UI can
    // report every installed plugin as unavailable even though the worker is
    // correctly embedded beside the shipped application executable.
    if let Ok(executable) = std::env::current_exe() {
        if let Some(parent) = executable.parent() {
            candidates.push(parent.join("hirari-plugin-host-worker"));
            candidates.push(parent.join("Contents/MacOS/hirari-plugin-host-worker"));
            if let Some(contents) = parent.parent() {
                candidates.push(contents.join("MacOS/hirari-plugin-host-worker"));
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    for candidate in candidates {
        if !seen.insert(candidate.clone()) {
            continue;
        }
        let Ok(output) = std::process::Command::new(candidate)
            .arg("--capabilities")
            .output()
        else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&output.stdout) {
            return WorkerCapabilities {
                clap: value
                    .get("clap")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                au: value
                    .get("au")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                vst3: value
                    .get("vst3")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            };
        }
    }
    WorkerCapabilities {
        clap: false,
        au: false,
        vst3: false,
    }
}

fn normalized(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Process-wide Plugin Manager registry. Every completed catalog scan
/// records its findings here via `record_scan` (the production caller
/// the collections API previously lacked); the in-memory store mirrors
/// the favorites/quarantine `OnceLock` idiom in the scan module.
fn manager_registry() -> &'static Mutex<PluginManagerRegistry> {
    static REGISTRY: OnceLock<Mutex<PluginManagerRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(PluginManagerRegistry::default()))
}

/// Snapshot of the recorded inspections (empty until the first scan
/// completes in this process).
pub fn manager_registry_snapshot() -> PluginManagerRegistry {
    manager_registry()
        .lock()
        .map(|registry| registry.clone())
        .unwrap_or_default()
}

/// Records one completed scan into the registry. The catalog scan is
/// filesystem-only and leaves the probe-reported identity fields
/// (vendor/version/architecture/bitness) at their empty/0 defaults
/// on `InstalledPlugin`; when a record *was* probe-filled, the real
/// values are carried through here, and only the still-empty fields
/// fall back to the explicit `unknown` sentinel / host pointer
/// width the registry validation requires — never invented values.
/// A quarantined binary is recorded blocked with its accurate
/// reason preserved (a failed scan keeps a preset `block_reason`
/// in `record_scan`).
fn record_catalog_scan(plugins: &[InstalledPlugin]) {
    let host_bitness: u8 = if std::mem::size_of::<usize>() >= 8 {
        64
    } else {
        32
    };
    let Ok(mut registry) = manager_registry().lock() else {
        return;
    };
    for plugin in plugins {
        let inspection = PluginInspection {
            id: plugin.id.clone(),
            name: plugin.name.clone(),
            vendor: if plugin.vendor.trim().is_empty() {
                "unknown".to_owned()
            } else {
                plugin.vendor.clone()
            },
            category: plugin.format.clone(),
            format: plugin.format.clone(),
            version: if plugin.version.trim().is_empty() {
                "unknown".to_owned()
            } else {
                plugin.version.clone()
            },
            path: plugin.path.clone(),
            bitness: if matches!(plugin.bitness, 32 | 64) {
                plugin.bitness
            } else {
                host_bitness
            },
            supports_f64: false,
            asio_guard: false,
            sidechain_inputs: 0,
            latency_samples: 0,
            hidden: false,
            block_reason: plugin
                .quarantined
                .then(|| PluginBlockReason::LoadFailure("quarantined".to_owned())),
        };
        let _ = registry.record_scan(inspection, !plugin.quarantined);
    }
}

/// Copy probe-reported identity (vendor/version/architecture/
/// bitness) from one worker `--params` probe document into a
/// catalog record. This is the probe-consumer site: the catalog
/// scan itself is filesystem-only and never fills these fields, so
/// they change only here, from values the format descriptor (or
/// the host the probe executed under) actually reported. Absent,
/// empty, over-long, or malformed probe values leave the record
/// untouched. Returns whether any field was applied.
pub fn apply_probe_metadata(plugin: &mut InstalledPlugin, probe_json: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(probe_json) else {
        return false;
    };
    let mut applied = false;
    let text = |key: &str| -> Option<String> {
        let text = value.get(key)?.as_str()?.trim();
        (!text.is_empty() && text.len() <= 256 && !text.contains('\0'))
            .then(|| text.to_owned())
    };
    if let Some(vendor) = text("vendor") {
        plugin.vendor = vendor;
        applied = true;
    }
    if let Some(version) = text("version") {
        plugin.version = version;
        applied = true;
    }
    if let Some(architecture) = text("architecture").or_else(|| text("arch")) {
        plugin.architecture = architecture;
        applied = true;
    }
    if let Some(bitness) = value.get("bitness").and_then(serde_json::Value::as_u64) {
        if matches!(bitness, 32 | 64) {
            plugin.bitness = bitness as u8;
            applied = true;
        }
    }
    applied
}

/// The catalog record for `path` with its probe-reported identity
/// filled in: locates the installed catalog row, runs the one-shot
/// worker probe, and applies the metadata. Errors when the path is
/// not in the catalog or the probe is unavailable — the record is
/// never returned with fabricated identity.
pub fn probed_installed_plugin(path: &str) -> Result<InstalledPlugin, String> {
    let requested = std::fs::canonicalize(path).map_err(|error| error.to_string())?;
    let mut plugin = scan()
        .into_iter()
        .find(|plugin| {
            std::fs::canonicalize(&plugin.path).ok().as_ref() == Some(&requested)
        })
        .ok_or_else(|| "plugin path is not in the installed catalog".to_owned())?;
    let probe = probe_worker_parameters(path)
        .ok_or_else(|| "plugin probe unavailable".to_owned())?;
    apply_probe_metadata(&mut plugin, &probe);
    Ok(plugin)
}

/// Every binary hash currently in the quarantine store, sorted.
/// Includes orphan hashes whose binary is no longer installed (no
/// catalog row) — those are exactly the entries that previously
/// had no listing or clear path.
pub fn quarantined_hashes() -> Vec<String> {
    let mut hashes: Vec<String> = quarantine_set()
        .lock()
        .map(|set| set.iter().cloned().collect())
        .unwrap_or_default();
    hashes.sort();
    hashes
}

/// Clear one quarantine-store entry by binary hash (the orphan
/// clear path: the binary may be gone, so no path-based API can
/// reach it). Persists before reporting success and rolls the
/// in-memory removal back when the persist fails, mirroring the
/// favorites/quarantine store idiom.
pub fn clear_quarantine_hash(binary_hash: &str) -> Result<bool, String> {
    let normalized = binary_hash.trim().to_ascii_lowercase();
    if normalized.len() != 64 || !normalized.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("invalid binary hash".to_owned());
    }
    let mut set = quarantine_set()
        .lock()
        .map_err(|_| "quarantine lock poisoned".to_owned())?;
    let Some(existing) = set
        .iter()
        .find(|hash| hash.eq_ignore_ascii_case(&normalized))
        .cloned()
    else {
        return Ok(false);
    };
    set.remove(&existing);
    if let Err(error) = persist_quarantine(&set) {
        set.insert(existing);
        return Err(error.to_string());
    }
    Ok(true)
}

/// Clear quarantine by concrete path without requiring a catalog
/// row: the binary identity is recomputed from the path itself, so
/// an installed-but-unscanned (or since-removed-from-roots) binary
/// can still be re-admitted. Returns whether an entry was removed.
pub fn clear_quarantine_by_path(path: &str) -> Result<bool, String> {
    let canonical = std::fs::canonicalize(path).map_err(|error| error.to_string())?;
    let (hash, bytes, _) = binary_identity(&canonical);
    if bytes == 0 || hash.is_empty() {
        return Err("plugin has no valid binary identity".to_owned());
    }
    clear_quarantine_hash(&hash)
}

/// Reactivate a manager-registry inspection after its path cleared
/// quarantine: the binary identity is re-read successfully and the
/// path is no longer quarantined, which is the isolated-rescan
/// success `PluginManagerRegistry::reactivate` requires. Returns
/// false when no inspection matches the path, the path is still
/// quarantined, or the entry may not be reactivated (32-bit).
pub fn reactivate_scanned_plugin_by_path(path: &str) -> bool {
    let Ok(requested) = std::fs::canonicalize(path) else {
        return false;
    };
    if is_quarantined_path(&requested.to_string_lossy()) {
        return false;
    }
    let Ok(mut registry) = manager_registry().lock() else {
        return false;
    };
    let id = registry
        .plugins
        .iter()
        .find(|plugin| {
            std::fs::canonicalize(&plugin.path).ok().as_ref() == Some(&requested)
        })
        .map(|plugin| plugin.id.clone());
    id.is_some_and(|id| registry.reactivate(&id, true))
}

fn block_reason_text(reason: &PluginBlockReason) -> String {
    match reason {
        PluginBlockReason::Unsupported32Bit => "unsupported_32bit".to_owned(),
        PluginBlockReason::ScanCrash => "scan_crash".to_owned(),
        PluginBlockReason::LoadFailure(message) => format!("load_failure: {message}"),
        PluginBlockReason::InvalidBinary => "invalid_binary".to_owned(),
    }
}

/// Diagnostic snapshot of the process-wide Plugin Manager registry
/// plus the quarantine store: every recorded inspection, the
/// blocklist subset (with human-readable reasons), the failed-scan
/// entries, all quarantined binary hashes (orphans included), the
/// effective scan roots (defaults/env/persisted with sources, read
/// fresh), and the most recent scan's failure entries.
/// The manager registry stores no failure counts, so
/// `failed_scans` carries one `{plugin_id, reason}` row per
/// scan/load-blocked inspection instead of invented counts. The
/// fingerprint scan-cache blacklist (`plugin_blacklist`) has no
/// listing API, so it is not enumerable here; its entries are
/// still clearable by path through the record-success export.
pub fn registry_snapshot_value() -> serde_json::Value {
    let registry = manager_registry_snapshot();
    let blocklist_entries = registry.blocklist();
    let blocklist: Vec<serde_json::Value> = blocklist_entries
        .iter()
        .map(|plugin| {
            let mut entry =
                serde_json::to_value(plugin).unwrap_or(serde_json::Value::Null);
            if let (Some(reason), serde_json::Value::Object(map)) =
                (&plugin.block_reason, &mut entry)
            {
                map.insert(
                    "block_reason_text".to_owned(),
                    serde_json::Value::String(block_reason_text(reason)),
                );
            }
            entry
        })
        .collect();
    let failed_scans: Vec<serde_json::Value> = registry
        .plugins
        .iter()
        .filter_map(|plugin| {
            let reason = plugin.block_reason.as_ref()?;
            matches!(
                reason,
                PluginBlockReason::ScanCrash | PluginBlockReason::LoadFailure(_)
            )
            .then(|| {
                serde_json::json!({
                    "plugin_id": plugin.id,
                    "reason": block_reason_text(reason),
                })
            })
        })
        .collect();
    let scan_failures = last_scan_failures();
    let scan_failure_count = scan_failures.len();
    serde_json::json!({
        "ok": true,
        "operation": "plugin_registry_snapshot",
        "registered_count": registry.plugins.len(),
        "plugins": registry.plugins,
        "blacklisted_ids": blocklist_entries
            .iter()
            .map(|plugin| plugin.id.clone())
            .collect::<Vec<_>>(),
        "failed_scans": failed_scans,
        "blocklist": blocklist,
        "quarantined_hashes": quarantined_hashes(),
        "effective_scan_roots": effective_scan_roots()
            .iter()
            .map(|root| serde_json::json!({
                "path": root.path.to_string_lossy(),
                "source": root.source,
            }))
            .collect::<Vec<_>>(),
        "scan_failures": scan_failures,
        "scan_failure_count": scan_failure_count,
    })
}

pub fn scan() -> Vec<InstalledPlugin> {
    scan_with_skipped_count().0
}

/// Full catalog scan plus the count of plugin-shaped candidates that
/// were skipped (unreadable/empty binary identity, uncanonicalizable
/// path, missing file stem, empty normalized name). Missing scan
/// roots and duplicate ids are not failures and never count. The
/// rescan diagnostic surfaces this count; the plain [`scan`] entry
/// keeps its historical signature for existing callers. Normal scans
/// consult the persisted identity cache (see
/// [`binary_identity_with_cache`]).
pub fn scan_with_skipped_count() -> (Vec<InstalledPlugin>, usize) {
    scan_with_skipped_count_mode(false)
}

/// Forced twin of [`scan_with_skipped_count`]: every candidate's
/// binary identity is recomputed from its contents, bypassing the
/// persisted identity cache for reads (freshly computed identities
/// are still stored back). This is the rescan diagnostic's path —
/// an explicit user rescan must never present a stale cached hash.
pub fn scan_with_skipped_count_forced() -> (Vec<InstalledPlugin>, usize) {
    scan_with_skipped_count_mode(true)
}

pub fn scan_with_skipped_count_mode(force_rehash: bool) -> (Vec<InstalledPlugin>, usize) {
    let (plugins, skipped_count, _) = scan_with_failures_mode(force_rehash);
    (plugins, skipped_count)
}

/// Full catalog scan plus the skipped count and the failure entries
/// (unreadable roots/folders, unreadable directory entries, and
/// candidates whose binary identity could not be computed). The
/// failures are also recorded process-wide (see
/// [`last_scan_failures`]) so snapshot diagnostics can surface them
/// after the fact. This is the rescan diagnostic's future-facing
/// shape; [`scan_with_skipped_count_forced`] keeps its historical
/// tuple for existing callers and discards the listing.
pub fn scan_with_failures_mode(force_rehash: bool) -> (Vec<InstalledPlugin>, usize, Vec<ScanFailure>) {
    scan_roots_with_failures(
        roots(),
        plugin_identity_cache_file().as_deref(),
        force_rehash,
    )
}

/// Forced twin of [`scan_with_failures_mode`] (the rescan path).
pub fn scan_with_failures_forced() -> (Vec<InstalledPlugin>, usize, Vec<ScanFailure>) {
    scan_with_failures_mode(true)
}

fn scan_roots_with_skipped_count(
    scan_roots: Vec<PathBuf>,
    cache_file: Option<&std::path::Path>,
    force_rehash: bool,
) -> (Vec<InstalledPlugin>, usize) {
    let (plugins, skipped_count, _) =
        scan_roots_with_failures(scan_roots, cache_file, force_rehash);
    (plugins, skipped_count)
}

fn scan_roots_with_failures(
    scan_roots: Vec<PathBuf>,
    cache_file: Option<&std::path::Path>,
    force_rehash: bool,
) -> (Vec<InstalledPlugin>, usize, Vec<ScanFailure>) {
    // Keep one entry per concrete binary/format.  A previous implementation
    // keyed by the display name, which silently discarded e.g. Vital's VST3
    // when its CLAP was also installed.  The browser needs to show every
    // available format so future plugins require no UI special case.
    let capabilities = worker_capabilities();
    let mut found = BTreeMap::<String, InstalledPlugin>::new();
    let mut skipped_count: usize = 0;
    // Persisted identity cache for this scan: loaded once, consulted
    // per candidate (unless forced), and written back pruned to the
    // candidates this scan actually identified. A cache that cannot
    // be read or written only costs rehashing, never scan results.
    let mut identity_cache = load_plugin_identity_cache(cache_file);
    let loaded_identity_cache = identity_cache.clone();
    let mut seen_candidate_paths: HashSet<String> = HashSet::new();
    let mut failures: Vec<ScanFailure> = Vec::new();
    for root in &scan_roots {
        let mut candidates = Vec::new();
        collect_candidates(root, &mut candidates, &mut failures);
        for path in candidates {
            let Some(format) = format_for(&path) else {
                skipped_count = skipped_count.saturating_add(1);
                continue;
            };
            let path = match canonical(path.clone()) {
                Some(path) => path,
                None => {
                    skipped_count = skipped_count.saturating_add(1);
                    // `canonical` discards the io error; re-derive it
                    // only for the (rare) failure row.
                    let reason = std::fs::canonicalize(&path)
                        .err()
                        .map(|error| error.to_string())
                        .unwrap_or_else(|| "unreadable path".to_owned());
                    push_scan_failure(&mut failures, &path, &reason);
                    continue;
                }
            };
            let Some(file_name) = path.file_stem().and_then(|v| v.to_str()) else {
                skipped_count = skipped_count.saturating_add(1);
                continue;
            };
            let (binary_hash, binary_bytes, modified_unix_seconds) =
                binary_identity_with_cache(&path, &mut identity_cache, force_rehash);
            // A bundle that cannot be read is not an installed/admissible
            // plugin.  Publishing it with the hash of an empty traversal
            // makes a permission error look like a valid cache entry and can
            // later fail much deeper in the sandbox admission path.
            if binary_bytes == 0 || binary_hash.is_empty() {
                skipped_count = skipped_count.saturating_add(1);
                push_scan_failure(
                    &mut failures,
                    &path,
                    "unreadable or empty binary identity",
                );
                continue;
            }
            let name = file_name.to_owned();
            let key = normalized(&name);
            if key.is_empty() {
                skipped_count = skipped_count.saturating_add(1);
                continue;
            }
            // An identified candidate: its identity-cache entry (if
            // any) survives this scan's pruning; everything else is
            // missing from the current roots and is dropped on save.
            seen_candidate_paths.insert(path.to_string_lossy().into_owned());
            // Keep every concrete format visible.  Whether it can be
            // instantiated is reported by the worker capability probe below.
            let path_key = path.to_string_lossy().to_ascii_lowercase();
            let id = format!("{key}.{format}.{}", content_fingerprint(&path_key));
            let quarantined = is_quarantined_hash(&binary_hash);
            let candidate = InstalledPlugin {
                id: id.clone(),
                name,
                format: format.to_owned(),
                path: path.to_string_lossy().into_owned(),
                installed: true,
                sandboxed: match format {
                    "clap" => capabilities.clap,
                    "vst3" => capabilities.vst3,
                    _ => capabilities.au,
                },
                capability: if quarantined {
                    "quarantined".to_owned()
                } else {
                    match format {
                        "clap" if capabilities.clap => "sandbox-ready".to_owned(),
                        "vst3" if capabilities.vst3 => "vst3-sandbox-ready".to_owned(),
                        "vst3" => "vst3-sdk-required".to_owned(),
                        "au" if capabilities.au => "au-sandbox-ready".to_owned(),
                        "au" => "au-worker-unavailable".to_owned(),
                        _ => "worker-unavailable".to_owned(),
                    }
                },
                binary_hash,
                binary_bytes,
                modified_unix_seconds,
                quarantined,
                tags: vec![format.to_owned()],
                favorite: false,
                // The catalog scan is filesystem-only and never loads
                // the binary, so probe-reported identity stays at
                // its honest empty/0 defaults here; only a later
                // probe-consumer fills these from the worker probe.
                vendor: String::new(),
                version: String::new(),
                architecture: String::new(),
                bitness: 0,
            };
            found.entry(id).or_insert(candidate);
        }
    }
    let plugins: Vec<InstalledPlugin> = found.into_values().collect();
    record_catalog_scan(&plugins);
    record_last_scan_failures(&failures);
    prune_plugin_identity_cache(&mut identity_cache, &seen_candidate_paths);
    if identity_cache != loaded_identity_cache {
        if let Some(cache_file) = cache_file {
            let _ = save_plugin_identity_cache_to(cache_file, &identity_cache);
        }
    }
    (plugins, skipped_count, failures)
}

fn content_fingerprint(value: &str) -> String {
    // This is only a stable catalog key, not an integrity hash.  Binary
    // identity is supplied by the native admission layer when instantiated.
    // Include the full canonical path so same-named plugins remain selectable.
    let mut hash = 0xcbf29ce484222325u64;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

pub fn resolve(alias: &str) -> Option<InstalledPlugin> {
    let (name_alias, requested_format) = alias
        .split_once('@')
        .or_else(|| alias.split_once(':'))
        .map_or((alias, None), |(name, format)| {
            (name, Some(format.to_ascii_lowercase()))
        });
    let requested = normalized(name_alias);
    let mut plugins = vec![
        InstalledPlugin {
            id: "hirari.internal.limiter".into(),
            name: "Hirari Limiter".into(),
            format: "internal".into(),
            path: "Hirari/Limiter".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime dynamics".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["dynamics".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
        InstalledPlugin {
            id: "hirari.internal.compressor".into(),
            name: "Hirari Compressor".into(),
            format: "internal".into(),
            path: "Hirari/Compressor".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime dynamics · assistant-ready".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["dynamics".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
        InstalledPlugin {
            id: "hirari.internal.gate".into(),
            name: "Hirari Gate".into(),
            format: "internal".into(),
            path: "Hirari/Gate".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime noise gate".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["dynamics".into(), "gate".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
        InstalledPlugin {
            id: "hirari.internal.saturation".into(),
            name: "Hirari Saturation".into(),
            format: "internal".into(),
            path: "Hirari/Saturation".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime tube saturation".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["color".into(), "saturation".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
        InstalledPlugin {
            id: "hirari.internal.transient".into(),
            name: "Hirari Transient Shaper".into(),
            format: "internal".into(),
            path: "Hirari/Transient".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime transient shaping".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["dynamics".into(), "transient".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
        InstalledPlugin {
            id: "hirari.internal.deesser".into(),
            name: "Hirari De-Esser".into(),
            format: "internal".into(),
            path: "Hirari/DeEsser".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime sibilance reduction".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["dynamics".into(), "de-esser".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
        InstalledPlugin {
            id: "hirari.internal.delay".into(),
            name: "Hirari Delay".into(),
            format: "internal".into(),
            path: "Hirari/Delay".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime tempo-synced delay".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["delay".into(), "time-based".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
        InstalledPlugin {
            id: "hirari.internal.reverb".into(),
            name: "Hirari Reverb".into(),
            format: "internal".into(),
            path: "Hirari/Reverb".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime algorithmic reverb".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["reverb".into(), "time-based".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
        InstalledPlugin {
            id: "hirari.internal.dynamiceq".into(),
            name: "Hirari Dynamic EQ".into(),
            format: "internal".into(),
            path: "Hirari/DynamicEQ".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime dynamic equalization".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["eq".into(), "dynamic".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
        InstalledPlugin {
            id: "hirari.internal.eq".into(),
            name: "Hirari EQ".into(),
            format: "internal".into(),
            path: "Hirari/EQ".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime parametric equalization".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["eq".into(), "parametric".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
        InstalledPlugin {
            id: "hirari.internal.midside".into(),
            name: "Hirari Mid/Side".into(),
            format: "internal".into(),
            path: "Hirari/MidSide".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime mid-side processing".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["mid-side".into(), "stereo".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
        InstalledPlugin {
            id: "hirari.internal.width".into(),
            name: "Hirari Stereo Width".into(),
            format: "internal".into(),
            path: "Hirari/Width".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime stereo width".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["stereo".into(), "width".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
    ];
    plugins.extend(scan());

    // An explicit catalog id is an unambiguous request and must win even
    // when the same plugin is installed in several formats.  Name-based
    // lookup is intentionally deterministic instead of depending on the
    // BTreeMap/hash suffix ordering used by discovery.
    if let Some(plugin) = plugins
        .iter()
        .find(|plugin| plugin.id == alias || normalized(&plugin.id) == normalized(alias))
    {
        return Some(plugin.clone());
    }
    const FORMAT_PRIORITY: [&str; 3] = ["clap", "vst3", "au"];
    plugins.sort_by_key(|plugin| {
        let format_rank = FORMAT_PRIORITY
            .iter()
            .position(|format| *format == plugin.format)
            .unwrap_or(FORMAT_PRIORITY.len());
        (format_rank, plugin.path.to_ascii_lowercase())
    });
    plugins.into_iter().find(|plugin| {
        normalized(&plugin.name) == requested
            && requested_format
                .as_deref()
                .is_none_or(|format| format == plugin.format)
    })
}

/// Return whether a concrete path belongs to a plugin discovered by the
/// installed-plugin scanner.  This is used by the command permission layer:
/// project-write clients may select system/user plugin bundles, but may not
/// turn an arbitrary executable path into a plugin load request.
pub fn is_admitted_path(path: &str) -> bool {
    let Ok(requested) = std::fs::canonicalize(path) else {
        return false;
    };
    scan().into_iter().any(|plugin| {
        plugin.installed
            && plugin.sandboxed
            && !plugin.quarantined
            && std::fs::canonicalize(&plugin.path).is_ok_and(|candidate| candidate == requested)
    })
}

#[cfg(test)]
mod scan_path_discovery_tests {
    use super::*;

    #[test]
    fn roots_compose_defaults_then_env_then_persisted_without_duplicates() {
        let composed = roots_with_extras(
            vec![PathBuf::from("/sys/clap"), PathBuf::from("/sys/vst3")],
            &[PathBuf::from("/env/plugins"), PathBuf::from("/sys/clap")],
            &[
                PathBuf::from("/persisted/plugins"),
                PathBuf::from("/env/plugins"),
            ],
        );
        assert_eq!(
            composed,
            vec![
                PathBuf::from("/sys/clap"),
                PathBuf::from("/sys/vst3"),
                PathBuf::from("/env/plugins"),
                PathBuf::from("/persisted/plugins"),
            ],
            "env extends defaults (never replaces) and persisted folders extend after env"
        );
    }

    #[test]
    fn platform_default_roots_are_per_os_with_injected_dirs() {
        let home = PathBuf::from("/home/tester");
        let pf = PathBuf::from(r"C:\Program Files");
        let common = PathBuf::from(r"C:\Program Files\Common Files");
        let appdata = PathBuf::from(r"C:\Users\tester\AppData\Roaming");
        let dirs = ScanRootDirs {
            home: Some(&home),
            program_files: Some(pf.as_path()),
            common_program_files: Some(common.as_path()),
            appdata: Some(appdata.as_path()),
        };
        // macOS: unchanged system + user Audio/Plug-Ins, CLAP/VST3/Components.
        assert_eq!(
            platform_default_scan_roots_for(ScanRootPlatform::MacOs, dirs),
            vec![
                PathBuf::from("/Library/Audio/Plug-Ins/CLAP"),
                PathBuf::from("/Library/Audio/Plug-Ins/VST3"),
                PathBuf::from("/Library/Audio/Plug-Ins/Components"),
                home.join("Library/Audio/Plug-Ins/CLAP"),
                home.join("Library/Audio/Plug-Ins/VST3"),
                home.join("Library/Audio/Plug-Ins/Components"),
            ]
        );
        // Linux: user ~/.vst3 + ~/.clap, then /usr/lib and /usr/local/lib.
        assert_eq!(
            platform_default_scan_roots_for(ScanRootPlatform::Linux, dirs),
            vec![
                home.join(".vst3"),
                home.join(".clap"),
                PathBuf::from("/usr/lib/vst3"),
                PathBuf::from("/usr/lib/clap"),
                PathBuf::from("/usr/local/lib/vst3"),
                PathBuf::from("/usr/local/lib/clap"),
            ]
        );
        // Windows: ProgramFiles Steinberg VST3, CommonProgramFiles
        // VST3 + CLAP, then APPDATA VST3.
        assert_eq!(
            platform_default_scan_roots_for(ScanRootPlatform::Windows, dirs),
            vec![
                pf.join("Steinberg").join("VST3"),
                common.join("VST3"),
                common.join("CLAP"),
                appdata.join("VST3"),
            ]
        );
        // Missing injected dirs contribute no user roots; absolute
        // system roots still list on macOS/Linux. Unsupported: none.
        let empty = ScanRootDirs::default();
        assert_eq!(
            platform_default_scan_roots_for(ScanRootPlatform::MacOs, empty).len(),
            3
        );
        assert_eq!(
            platform_default_scan_roots_for(ScanRootPlatform::Linux, empty),
            vec![
                PathBuf::from("/usr/lib/vst3"),
                PathBuf::from("/usr/lib/clap"),
                PathBuf::from("/usr/local/lib/vst3"),
                PathBuf::from("/usr/local/lib/clap"),
            ]
        );
        assert!(
            platform_default_scan_roots_for(ScanRootPlatform::Windows, empty).is_empty()
        );
        assert!(
            platform_default_scan_roots_for(ScanRootPlatform::Unsupported, dirs).is_empty()
        );
    }

    #[test]
    fn effective_roots_keep_first_source_on_duplicates() {
        let composed = effective_scan_roots_with(
            vec![PathBuf::from("/a"), PathBuf::from("/b")],
            &[PathBuf::from("/b"), PathBuf::from("/c")],
            &[
                PathBuf::from("/c"),
                PathBuf::from("/d"),
                PathBuf::from("/a"),
            ],
        );
        let summary: Vec<(&str, &str)> = composed
            .iter()
            .map(|root| (root.path.to_str().unwrap(), root.source.as_str()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("/a", "default"),
                ("/b", "default"),
                ("/c", "env"),
                ("/d", "persisted"),
            ],
            "defaults then env then persisted, first source wins on duplicates"
        );
    }

    #[test]
    fn scan_failure_listing_names_empty_identity_and_never_missing_roots() {
        let nonce = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "hirari-scan-failures-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("GoodProbe.vst3"),
            b"hirari readable fake plugin bytes\n",
        )
        .unwrap();
        std::fs::write(root.join("EmptyProbe.vst3"), b"").unwrap();

        let (plugins, skipped, failures) =
            scan_roots_with_failures(vec![root.clone()], None, false);
        assert!(
            plugins.iter().any(|plugin| plugin.name == "GoodProbe"),
            "readable fixture must scan: {plugins:?}"
        );
        assert!(skipped >= 1, "empty fixture counts as skipped: {skipped}");
        let failure = failures
            .iter()
            .find(|failure| failure.path.ends_with("EmptyProbe.vst3"))
            .unwrap_or_else(|| panic!("empty identity must list as a failure: {failures:?}"));
        assert!(
            failure.reason.contains("identity"),
            "identity failure names its reason: {failure:?}"
        );

        // A missing root is not a failure: defaults normally do not
        // all exist, and listing them would be pure noise.
        let missing = root.join("definitely-missing-root");
        let (plugins, skipped, failures) =
            scan_roots_with_failures(vec![missing.clone()], None, false);
        assert!(plugins.is_empty());
        assert_eq!(skipped, 0);
        assert!(
            failures
                .iter()
                .all(|failure| failure.path != missing.to_string_lossy()),
            "missing roots never list as failures: {failures:?}"
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn scan_failure_listing_names_unreadable_directories() {
        use std::os::unix::fs::PermissionsExt;
        let nonce = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "hirari-scan-unreadable-{}-{nonce}",
            std::process::id()
        ));
        let locked = root.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(locked.join("HiddenProbe.vst3"), b"unreachable bytes\n").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root (or a CAP_DAC_OVERRIDE runner) ignores mode bits; the
        // unreadable fixture is then meaningless, so restore and skip
        // the assertion rather than flaking.
        let still_readable = std::fs::read_dir(&locked).is_ok();
        let (_, _, failures) = if still_readable {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
            let _ = std::fs::remove_dir_all(&root);
            return;
        } else {
            scan_roots_with_failures(vec![root.clone()], None, false)
        };
        let failure = failures
            .iter()
            .find(|failure| failure.path.ends_with("locked"))
            .unwrap_or_else(|| panic!("unreadable dir must list as a failure: {failures:?}"));
        assert!(
            !failure.reason.is_empty(),
            "the io reason rides with the path: {failure:?}"
        );
        assert!(
            failures
                .iter()
                .all(|failure| !failure.path.ends_with("HiddenProbe.vst3")),
            "the hidden candidate is never reached, so it cannot list: {failures:?}"
        );
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn registry_snapshot_carries_effective_roots_and_scan_failures() {
        let snapshot = registry_snapshot_value();
        let roots = snapshot
            .get("effective_scan_roots")
            .and_then(serde_json::Value::as_array)
            .expect("effective_scan_roots array");
        for root in roots {
            assert!(root.get("path").and_then(serde_json::Value::as_str).is_some());
            assert!(
                root.get("source")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|source| ["default", "env", "persisted"].contains(&source)),
                "source labels are default/env/persisted: {root}"
            );
        }
        if matches!(
            current_scan_root_platform(),
            ScanRootPlatform::MacOs | ScanRootPlatform::Linux
        ) {
            assert!(
                roots.iter().any(|root| root.get("source").and_then(serde_json::Value::as_str)
                    == Some("default")),
                "platform defaults always list on macOS/Linux: {snapshot}"
            );
        }
        let failures = snapshot
            .get("scan_failures")
            .and_then(serde_json::Value::as_array)
            .expect("scan_failures array");
        assert_eq!(
            snapshot.get("scan_failure_count").and_then(serde_json::Value::as_u64),
            Some(failures.len() as u64),
            "count matches the listing in the same snapshot: {snapshot}"
        );
    }

    #[test]
    fn persisted_paths_parse_trims_filters_and_dedupes() {
        let parsed = persisted_plugin_scan_paths_from_json(
            "{\"plugin_scan_paths\":[\" /a \",\"/a\",\"\",7,\"/b\",\"/bad\\u0000x\"]}",
        );
        assert_eq!(parsed, vec![PathBuf::from("/a"), PathBuf::from("/b")]);
        assert!(persisted_plugin_scan_paths_from_json("not json").is_empty());
        assert!(persisted_plugin_scan_paths_from_json("{}").is_empty());
    }

    #[test]
    fn completed_scan_records_inspections_into_the_registry() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "hirari-scan-registry-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("RegistryProbeFake.vst3"),
            b"hirari fake plugin bytes for the registry scan test\n",
        )
        .unwrap();
        std::fs::write(root.join("RegistryProbeEmpty.vst3"), b"").unwrap();

        let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
        // `HIRARI_PLUGIN_PATHS` is process-global and other tests set
        // it too; retry a few scans so a parallel overwrite mid-scan
        // cannot make this assertion flake on another fixture's roots.
        let mut plugins = Vec::new();
        let mut skipped = 0usize;
        for _ in 0..5 {
            std::env::set_var("HIRARI_PLUGIN_PATHS", root.to_string_lossy().as_ref());
            let attempt = scan_with_skipped_count();
            if attempt
                .0
                .iter()
                .any(|plugin| plugin.name == "RegistryProbeFake")
            {
                plugins = attempt.0;
                skipped = attempt.1;
                break;
            }
            plugins = attempt.0;
            skipped = attempt.1;
        }
        match &previous_paths {
            Some(value) => std::env::set_var("HIRARI_PLUGIN_PATHS", value),
            None => std::env::remove_var("HIRARI_PLUGIN_PATHS"),
        }

        assert!(
            plugins
                .iter()
                .any(|plugin| plugin.name == "RegistryProbeFake"),
            "the fixture plugin must be found: {plugins:?}"
        );
        assert!(
            skipped >= 1,
            "the empty fixture bundle must count as skipped, got {skipped}"
        );
        let registry = manager_registry_snapshot();
        let recorded = registry
            .plugins
            .iter()
            .find(|plugin| plugin.name == "RegistryProbeFake")
            .expect("a completed scan must record its inspections");
        assert_eq!(recorded.format, "vst3");
        assert!(recorded.path.ends_with("RegistryProbeFake.vst3"));
        assert_eq!(
            recorded.block_reason, None,
            "a readable non-quarantined plugin records unblocked"
        );
        assert!(registry.validate(), "recorded inspections must validate");
        let _ = std::fs::remove_dir_all(root);
    }

    // --- persisted identity cache -------------------------------------------
    //
    // These tests drive the cache helpers (and, for the scan-level
    // test, `scan_roots_with_skipped_count` with explicit roots/cache
    // file) rather than process-global env vars, so parallel scans in
    // other tests cannot flip their roots or cache file mid-test.

    fn identity_cache_temp_dir(label: &str) -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "hirari-identity-cache-{label}-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn set_file_modified(path: &std::path::Path, modified: std::time::SystemTime) {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
    }

    fn epoch_ns(time: std::time::SystemTime) -> u64 {
        u64::try_from(time.duration_since(UNIX_EPOCH).unwrap().as_nanos()).unwrap()
    }

    /// One fixture bundle: `<root>/<name>.vst3/{main.bin,sub/data.bin}`.
    /// Returns the temp root, the canonical bundle path and `main.bin`.
    fn identity_cache_fixture(label: &str, name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = identity_cache_temp_dir(label);
        let bundle = root.join(format!("{name}.vst3"));
        std::fs::create_dir_all(bundle.join("sub")).unwrap();
        std::fs::write(bundle.join("main.bin"), vec![b'a'; 32]).unwrap();
        std::fs::write(bundle.join("sub/data.bin"), vec![b'd'; 16]).unwrap();
        let main = bundle.join("main.bin");
        let canonical_bundle = std::fs::canonicalize(&bundle).unwrap();
        (root, canonical_bundle, main)
    }

    /// A full load -> consult -> prune -> save round trip through the
    /// cache file, as one scan performs it.
    fn identity_via_cache_file(
        path: &std::path::Path,
        cache_file: &std::path::Path,
        force_rehash: bool,
    ) -> (String, u64, u64) {
        let mut cache = load_plugin_identity_cache_from(cache_file);
        let result = binary_identity_with_cache(path, &mut cache, force_rehash);
        let mut seen = HashSet::new();
        if result.1 > 0 && !result.0.is_empty() {
            seen.insert(path.to_string_lossy().into_owned());
        }
        prune_plugin_identity_cache(&mut cache, &seen);
        save_plugin_identity_cache_to(cache_file, &cache).unwrap();
        result
    }

    #[test]
    fn identity_cache_hit_force_and_metadata_invalidation() {
        let (root, bundle, main) = identity_cache_fixture("probe", "CacheProbe");
        let cache_file = root.join("config/plugin-identity-cache.json");
        let key = bundle.to_string_lossy().into_owned();
        let original_mtime = std::fs::metadata(&main).unwrap().modified().unwrap();

        let (hash_a, bytes, modified_secs) =
            identity_via_cache_file(&bundle, &cache_file, false);
        assert_eq!(bytes, 48);
        assert_eq!(hash_a.len(), 64);
        assert_eq!(modified_secs, epoch_ns(original_mtime) / 1_000_000_000);
        assert!(cache_file.is_file(), "the first scan persists the cache");
        let stored = load_plugin_identity_cache_from(&cache_file)
            .get(&key)
            .expect("the fixture entry is persisted")
            .clone();
        assert_eq!(stored.binary_hash, hash_a);
        let fingerprint_a = stored.metadata.metadata_fingerprint.clone();

        // Same-size content change with the mtime restored: the
        // metadata fingerprint still matches, so the cached scan
        // returns the stale hash without reading contents. This is
        // the documented import-cache-style heuristic limit — direct
        // recomputation proves the bytes really did change.
        std::fs::write(&main, vec![b'b'; 32]).unwrap();
        set_file_modified(&main, original_mtime);
        assert_ne!(
            binary_identity(&bundle).0, hash_a,
            "the rewritten bytes hash differently when actually read"
        );
        let (stale_hash, _, _) = identity_via_cache_file(&bundle, &cache_file, false);
        assert_eq!(stale_hash, hash_a, "a metadata hit short-circuits the rehash");

        // The rescan path forces recomputation despite that hit and
        // stores the fresh hash under the (unchanged) fingerprint.
        let (hash_b, _, _) = identity_via_cache_file(&bundle, &cache_file, true);
        assert_ne!(hash_b, hash_a);
        let stored = load_plugin_identity_cache_from(&cache_file)
            .get(&key)
            .expect("the forced identity is persisted")
            .clone();
        assert_eq!(stored.binary_hash, hash_b);
        assert_eq!(stored.metadata.metadata_fingerprint, fingerprint_a);

        // Rewriting the identical bytes with a bumped mtime misses
        // the cache (metadata changed), recomputes the same content
        // hash, and refreshes the stored fingerprint.
        let bumped = original_mtime + std::time::Duration::from_secs(10);
        std::fs::write(&main, vec![b'b'; 32]).unwrap();
        set_file_modified(&main, bumped);
        let (recomputed_b, _, _) = identity_via_cache_file(&bundle, &cache_file, false);
        assert_eq!(recomputed_b, hash_b);
        let stored = load_plugin_identity_cache_from(&cache_file)
            .get(&key)
            .expect("the refreshed entry is persisted")
            .clone();
        assert_ne!(stored.metadata.metadata_fingerprint, fingerprint_a);
        assert_eq!(stored.metadata.max_mtime_ns, epoch_ns(bumped));

        // A further same-size change at a new mtime is a miss and
        // yields the new content hash.
        std::fs::write(&main, vec![b'c'; 32]).unwrap();
        set_file_modified(&main, original_mtime + std::time::Duration::from_secs(20));
        let (hash_c, _, _) = identity_via_cache_file(&bundle, &cache_file, false);
        assert_ne!(hash_c, hash_b);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn identity_cache_corrupt_or_wrong_version_loads_empty_and_prune_drops_missing() {
        let (root, bundle, _main) = identity_cache_fixture("corrupt", "CacheCorrupt");
        let cache_file = root.join("plugin-identity-cache.json");
        let key = bundle.to_string_lossy().into_owned();

        std::fs::write(&cache_file, "not json {{{").unwrap();
        assert!(
            load_plugin_identity_cache_from(&cache_file).is_empty(),
            "a corrupt cache is treated as empty, never fatal"
        );
        let (hash, _, _) = identity_via_cache_file(&bundle, &cache_file, false);
        assert_eq!(hash.len(), 64);
        let mut cache = load_plugin_identity_cache_from(&cache_file);
        assert_eq!(cache.len(), 1, "the next save rewrites a valid cache");
        assert_eq!(cache[&key].binary_hash, hash);

        // Pruning keeps only paths seen in the scan.
        let entry = cache[&key].clone();
        cache.insert("/definitely/missing/GoneProbe.vst3".to_owned(), entry);
        let seen: HashSet<String> = [key.clone()].into_iter().collect();
        prune_plugin_identity_cache(&mut cache, &seen);
        assert_eq!(cache.len(), 1);
        assert!(cache.contains_key(&key));

        // A cache from another schema version is ignored wholesale.
        save_plugin_identity_cache_to(&cache_file, &cache).unwrap();
        let text = std::fs::read_to_string(&cache_file).unwrap();
        std::fs::write(
            &cache_file,
            text.replacen("\"version\":1", "\"version\":999", 1),
        )
        .unwrap();
        assert!(load_plugin_identity_cache_from(&cache_file).is_empty());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn scan_uses_persisted_identity_cache_and_forced_scan_bypasses_it() {
        let (root, bundle, main) = identity_cache_fixture("scan", "CacheScanProbe");
        let scan_root = root.clone();
        let cache_file = root.join("config/plugin-identity-cache.json");
        let key = bundle.to_string_lossy().into_owned();
        let original_mtime = std::fs::metadata(&main).unwrap().modified().unwrap();

        let scan_hash = |force: bool| {
            let (plugins, skipped) = scan_roots_with_skipped_count(
                vec![scan_root.clone()],
                Some(&cache_file),
                force,
            );
            assert_eq!(skipped, 0, "the fixture bundle must not be skipped");
            plugins
                .iter()
                .find(|plugin| plugin.name == "CacheScanProbe")
                .expect("the fixture plugin is found")
                .binary_hash
                .clone()
        };

        let hash_a = scan_hash(false);
        assert!(cache_file.is_file(), "the scan persists its identity cache");
        assert_eq!(
            load_plugin_identity_cache_from(&cache_file)[&key].binary_hash,
            hash_a
        );

        // Content change hidden by restoring the mtime: the normal
        // scan presents the cached (stale) hash, the forced rescan
        // recomputes and re-stores the true one.
        std::fs::write(&main, vec![b'b'; 32]).unwrap();
        set_file_modified(&main, original_mtime);
        assert_eq!(scan_hash(false), hash_a);
        let hash_b = scan_hash(true);
        assert_ne!(hash_b, hash_a);
        assert_eq!(
            load_plugin_identity_cache_from(&cache_file)[&key].binary_hash,
            hash_b
        );

        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod probe_metadata_and_snapshot_tests {
    use super::*;

    fn sample_plugin() -> InstalledPlugin {
        InstalledPlugin {
            id: "sample.clap.abc".into(),
            name: "Sample".into(),
            format: "clap".into(),
            path: "/plugins/Sample.clap".into(),
            installed: true,
            sandboxed: true,
            capability: "sandbox-ready".into(),
            binary_hash: "b".repeat(64),
            binary_bytes: 10,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["clap".into()],
            favorite: false,
            vendor: String::new(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        }
    }

    #[test]
    fn probe_metadata_threads_into_the_catalog_record() {
        let mut plugin = sample_plugin();
        let applied = apply_probe_metadata(
            &mut plugin,
            "{\"parameters\":[],\"vendor\":\"Acme\",\"version\":\"2.0\",\
             \"arch\":\"x86_64\",\"architecture\":\"x86_64\",\"bitness\":64}",
        );
        assert!(applied);
        assert_eq!(plugin.vendor, "Acme");
        assert_eq!(plugin.version, "2.0");
        assert_eq!(plugin.architecture, "x86_64");
        assert_eq!(plugin.bitness, 64);

        // `architecture` wins over the `arch` alias, and a 32-bit
        // report is accepted as-is (the registry layer, not the
        // catalog, decides 32-bit support).
        let mut plugin = sample_plugin();
        assert!(apply_probe_metadata(
            &mut plugin,
            "{\"parameters\":[],\"arch\":\"arm64\",\"bitness\":32}",
        ));
        assert_eq!(plugin.architecture, "arm64");
        assert_eq!(plugin.bitness, 32);

        // Legacy probe documents and junk leave the record untouched.
        let mut plugin = sample_plugin();
        assert!(!apply_probe_metadata(&mut plugin, "{\"parameters\":[]}"));
        assert!(!apply_probe_metadata(&mut plugin, "not json"));
        assert!(!apply_probe_metadata(
            &mut plugin,
            "{\"parameters\":[],\"bitness\":128}"
        ));
        assert_eq!(plugin.vendor, "");
        assert_eq!(plugin.bitness, 0);
    }

    /// Seed a blocked manager-registry entry plus a quarantine hash,
    /// verify the snapshot diagnostic lists both, then clear by path
    /// and verify the entry is reactivated and the hash gone.
    #[test]
    fn registry_snapshot_lists_seeded_block_then_clear_by_path_reactivates() {
        let nonce = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "hirari-r16-snapshot-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let fake = root.join("SnapshotProbe.vst3");
        std::fs::write(&fake, format!("hirari snapshot probe {nonce}\n")).unwrap();
        let fake_text = std::fs::canonicalize(&fake)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let (hash, bytes, _) = binary_identity(&fake);
        assert!(bytes > 0 && hash.len() == 64);

        let host_bitness: u8 = if std::mem::size_of::<usize>() >= 8 {
            64
        } else {
            32
        };
        let inspection_id = format!("r16snapshot{nonce}");
        {
            let mut set = quarantine_set().lock().expect("quarantine lock");
            set.insert(hash.clone());
        }
        {
            let mut registry = manager_registry().lock().expect("registry lock");
            let recorded = registry.record_scan(
                PluginInspection {
                    id: inspection_id.clone(),
                    name: "SnapshotProbe".into(),
                    vendor: "unknown".into(),
                    category: "vst3".into(),
                    format: "vst3".into(),
                    version: "unknown".into(),
                    path: fake_text.clone(),
                    bitness: host_bitness,
                    supports_f64: false,
                    asio_guard: false,
                    sidechain_inputs: 0,
                    latency_samples: 0,
                    hidden: false,
                    block_reason: Some(PluginBlockReason::LoadFailure(
                        "quarantined".into(),
                    )),
                },
                false,
            );
            assert!(recorded, "the seeded inspection must record");
        }

        let snapshot = registry_snapshot_value();
        let blacklisted = snapshot
            .get("blacklisted_ids")
            .and_then(serde_json::Value::as_array)
            .expect("blacklisted_ids array");
        assert!(
            blacklisted.iter().any(|id| id.as_str() == Some(&inspection_id)),
            "seeded entry must list as blacklisted: {snapshot}"
        );
        let blocklist = snapshot
            .get("blocklist")
            .and_then(serde_json::Value::as_array)
            .expect("blocklist array");
        let entry = blocklist
            .iter()
            .find(|entry| entry.get("id").and_then(serde_json::Value::as_str) == Some(&inspection_id))
            .expect("seeded entry must list on the blocklist");
        assert_eq!(
            entry.get("path").and_then(serde_json::Value::as_str),
            Some(fake_text.as_str())
        );
        assert_eq!(
            entry.get("block_reason_text").and_then(serde_json::Value::as_str),
            Some("load_failure: quarantined")
        );
        let failed = snapshot
            .get("failed_scans")
            .and_then(serde_json::Value::as_array)
            .expect("failed_scans array");
        assert!(
            failed
                .iter()
                .any(|row| row.get("plugin_id").and_then(serde_json::Value::as_str)
                    == Some(&inspection_id)),
            "seeded entry must list as a failed scan: {snapshot}"
        );
        let hashes = snapshot
            .get("quarantined_hashes")
            .and_then(serde_json::Value::as_array)
            .expect("quarantined_hashes array");
        assert!(
            hashes
                .iter()
                .any(|value| value.as_str() == Some(&hash)),
            "seeded hash must list: {snapshot}"
        );

        // Clear by path (recomputes the hash, no catalog row needed),
        // then reactivate; the snapshot must no longer list either.
        assert!(
            clear_quarantine_by_path(&fake_text).expect("clear by path"),
            "the seeded hash must clear by path"
        );
        assert!(!is_quarantined_hash(&hash));
        assert!(reactivate_scanned_plugin_by_path(&fake_text));
        let after = registry_snapshot_value();
        let after_ids = after
            .get("blacklisted_ids")
            .and_then(serde_json::Value::as_array)
            .expect("blacklisted_ids array");
        assert!(
            !after_ids
                .iter()
                .any(|id| id.as_str() == Some(&inspection_id)),
            "cleared entry must leave the blocklist: {after}"
        );
        // Clearing again is a no-op success, and junk hashes fail.
        assert!(!clear_quarantine_by_path(&fake_text).expect("second clear"));
        assert!(clear_quarantine_hash("not-a-hash").is_err());

        let _ = std::fs::remove_dir_all(root);
    }
}
