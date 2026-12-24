//! Minimal user preference toggles shared by the AmeUI surface and any tooling. Reads/writes
//! the same `hirari-ui/project-path.json` settings file the rest of Hirari uses.
//!
//! Writes are per-key: each `store_*` helper merges only the key it owns
//! (via [`merge_key`], which re-reads the current document), so a writer
//! never rewrites keys it did not change from a stale snapshot — a
//! concurrent writer's newer values for other keys survive. The
//! preference keys are independent settings, so there is no cross-key
//! snapshot consistency to preserve: each single-key merge is atomic on
//! its own (temp file + rename + `sync_all`), and a crash can at worst
//! leave a mix of per-key generations, never a torn document.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, PartialEq, serde::Deserialize, serde::Serialize)]
struct Preferences {
    #[serde(default)]
    focus_mode: bool,
    /// Mixer visibility override: when true the desk also draws strips
    /// for hidden tracks (Cubase-style "show hidden"). Default false —
    /// hidden tracks are excluded from the mixer by default.
    #[serde(default)]
    mixer_show_hidden: bool,
    /// Preferred mixer strip width as a percent of the scale the
    /// existing fit system would choose for the panel (100 = the
    /// historical auto-fit exactly). `Option` so a missing key stays
    /// distinguishable from a stored value; every read goes through
    /// [`clamp_mixer_strip_width_percent`] (60..=180, default 100).
    #[serde(default)]
    mixer_strip_width_percent: Option<u64>,
    /// Extra plugin scan folders from the Plugin Manager card. The core
    /// catalog (`amekit-plugin-catalog`) appends these after its
    /// platform defaults and after `HIRARI_PLUGIN_PATHS`.
    #[serde(default)]
    plugin_scan_paths: Vec<String>,
    /// Undo history depth (entries retained on the undo stack). Kept as
    /// raw `Option<u64>` so a missing key stays distinguishable from a
    /// stored 0; every read goes through [`clamp_undo_max_depth`]. The
    /// engine reads the same key core-side at engine creation
    /// (`engine_session::persisted_undo_max_depth`), mirroring the
    /// plugin-scan-paths precedent; the settings card also applies it
    /// live through `HirariCore::set_undo_max_depth`.
    #[serde(default)]
    undo_max_depth: Option<u64>,
    /// Timed-autosave interval in seconds; `0` means the timed autosave
    /// is off. `Option` for the same missing-vs-zero reason as above —
    /// a missing key means the 300s default, a stored `0` means off.
    #[serde(default)]
    autosave_interval_secs: Option<u64>,
    /// Render-in-Place tail choice (index into the shared
    /// None/1s/2s/5s/10s/30s list). `Option` so missing means the
    /// historical default index 1 (1s), matching the RIP options
    /// thread-local default in `shell/render_in_place.rs`.
    #[serde(default)]
    rip_tail_index: Option<u64>,
    /// Freeze tail choice (same index list). Missing means the
    /// historical default index 2 (2s, the old `FREEZE_TAIL_SECONDS`).
    #[serde(default)]
    freeze_tail_index: Option<u64>,
    /// Freeze wet/dry capture choice (`true` = WET post-fader baked,
    /// `false` = DRY pre-fader). Missing means DRY, matching the
    /// freeze wet/dry thread-local default in
    /// `shell/render_in_place.rs`.
    #[serde(default)]
    freeze_wet: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            focus_mode: false,
            mixer_show_hidden: false,
            mixer_strip_width_percent: None,
            plugin_scan_paths: Vec::new(),
            undo_max_depth: None,
            autosave_interval_secs: None,
            rip_tail_index: None,
            freeze_tail_index: None,
            freeze_wet: false,
        }
    }
}

/// Undo-depth bounds (round-15 P3-12). The default keeps the historical
/// `UNDO_MAX_DEPTH = 128`. The floor of 8 stops a hand-edited or corrupt
/// `0`/`1` from silently gutting undo (the undo manager itself still
/// accepts any depth ≥ 1 for its internal callers/tests); the ceiling of
/// 1024 bounds the native callback contexts the history retains (two per
/// entry, more per transaction) — memory the trim tracks by count only,
/// never by bytes, so an unbounded count is the one unbounded resource.
/// Mirrored core-side in `engine_session` (the bridge must not depend on
/// this crate, same as the scan-path file resolution mirror).
pub(crate) const UNDO_MAX_DEPTH_DEFAULT: usize = 128;
pub(crate) const UNDO_MAX_DEPTH_MIN: usize = 8;
pub(crate) const UNDO_MAX_DEPTH_MAX: usize = 1024;

/// Autosave-interval bounds (round-15 P3-12). Default 300s keeps the
/// historical `AUTOSAVE_INTERVAL`. `0` disables the timed autosave. The
/// enabled floor of 15s keeps a hand-edited tiny value from making the
/// poll write the whole project file several times a minute; the ceiling
/// of 3600s (1h) keeps "enabled" meaningfully crash-protective.
pub(crate) const AUTOSAVE_INTERVAL_SECS_DEFAULT: u64 = 300;
pub(crate) const AUTOSAVE_INTERVAL_SECS_MIN: u64 = 15;
pub(crate) const AUTOSAVE_INTERVAL_SECS_MAX: u64 = 3600;

/// The applied undo depth for a raw stored value: missing → default,
/// anything else clamped into `8..=1024` (in the `u64` domain first, so
/// an absurd hand-edited value saturates instead of wrapping `usize`).
pub(crate) fn clamp_undo_max_depth(value: Option<u64>) -> usize {
    value.map_or(UNDO_MAX_DEPTH_DEFAULT, |value| {
        value.clamp(UNDO_MAX_DEPTH_MIN as u64, UNDO_MAX_DEPTH_MAX as u64) as usize
    })
}

/// Tail-index defaults mirroring `shell/render_in_place.rs`
/// (`RIP_DEFAULT_TAIL_INDEX` = 1s, freeze default = 2s). Indices
/// clamp into the six-entry tail list (`0..=5`).
pub(crate) const RIP_TAIL_INDEX_DEFAULT: u32 = 1;
pub(crate) const FREEZE_TAIL_INDEX_DEFAULT: u32 = 2;

pub(crate) fn clamp_tail_index(value: Option<u64>, default: u32) -> u32 {
    value.map_or(default, |value| value.min(5) as u32)
}

/// Mixer strip-width bounds. Default 100 keeps the historical auto-fit
/// scale exactly; the floor keeps strips tappable at dock fit scales
/// and the ceiling bounds scrollable content growth.
pub(crate) const MIXER_STRIP_WIDTH_PERCENT_DEFAULT: u32 = 100;
pub(crate) const MIXER_STRIP_WIDTH_PERCENT_MIN: u32 = 60;
pub(crate) const MIXER_STRIP_WIDTH_PERCENT_MAX: u32 = 180;

pub(crate) fn clamp_mixer_strip_width_percent(value: Option<u64>) -> u32 {
    value.map_or(MIXER_STRIP_WIDTH_PERCENT_DEFAULT, |value| {
        value.clamp(
            u64::from(MIXER_STRIP_WIDTH_PERCENT_MIN),
            u64::from(MIXER_STRIP_WIDTH_PERCENT_MAX),
        ) as u32
    })
}

/// The applied autosave interval seconds for a raw stored value:
/// missing → 300, stored `0` → off, otherwise clamped into `15..=3600`.
pub(crate) fn clamp_autosave_interval_secs(value: Option<u64>) -> u64 {
    match value {
        None => AUTOSAVE_INTERVAL_SECS_DEFAULT,
        Some(0) => 0,
        Some(value) => value.clamp(AUTOSAVE_INTERVAL_SECS_MIN, AUTOSAVE_INTERVAL_SECS_MAX),
    }
}

fn settings_path() -> Option<PathBuf> {
    let config = std::env::var_os("HIRARI_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| {
            std::env::var_os("APPDATA").map(PathBuf::from).or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
            })
        })?;
    Some(config.join("hirari-ui").join("project-path.json"))
}

fn load_at(path: &Path) -> Preferences {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Preferences>(&text).ok())
        .unwrap_or_default()
}

fn load() -> Preferences {
    let Some(path) = settings_path() else {
        return Preferences::default();
    };
    load_at(&path)
}

fn settings_path_required() -> std::io::Result<PathBuf> {
    settings_path().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Hirari configuration directory is unavailable",
        )
    })
}

/// Merges one key into the shared config document, preserving every other
/// key (recent projects, focus mode, audio settings). Atomic: temp file +
/// rename, so a crash mid-write cannot destroy the document.
pub(crate) fn merge_key(path: &Path, key: &str, value: &serde_json::Value) -> std::io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid settings path")
    })?;
    fs::create_dir_all(parent)?;
    // Read-modify-write preserves every other key in the file (project
    // paths, recents, audio library path) for the legacy surface.
    let mut merged =
        serde_json::from_str::<serde_json::Value>(&fs::read_to_string(path).unwrap_or_default())
            .unwrap_or_else(|_| serde_json::json!({}));
    let object = merged.as_object_mut().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "project-path.json is not an object",
        )
    })?;
    object.insert(key.to_owned(), value.clone());
    let serialized = serde_json::to_vec(&merged).map_err(std::io::Error::other)?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".project-path-{}-{nonce}-{temp_id}.tmp",
        std::process::id()
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(&serialized)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        #[cfg(unix)]
        File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

// Per-key writers: each merges ONLY the key it owns. `merge_key`
// re-reads the current document immediately before its atomic rename,
// so a concurrent writer's newer value for any other key (written
// after this process loaded whatever snapshot it may hold) survives
// untouched — including values this writer would have normalized had
// it rewritten them from a stale snapshot. The public `store_*`
// helpers below delegate here; they must NOT load a snapshot and
// write it back, which is exactly the clobber this eliminates.

fn store_focus_mode_at(path: &Path, focus_mode: bool) -> std::io::Result<()> {
    merge_key(path, "focus_mode", &serde_json::Value::Bool(focus_mode))
}

fn store_mixer_show_hidden_at(path: &Path, mixer_show_hidden: bool) -> std::io::Result<()> {
    merge_key(
        path,
        "mixer_show_hidden",
        &serde_json::Value::Bool(mixer_show_hidden),
    )
}

fn store_mixer_strip_width_percent_at(path: &Path, percent: u32) -> std::io::Result<u32> {
    let clamped = clamp_mixer_strip_width_percent(Some(u64::from(percent)));
    merge_key(
        path,
        "mixer_strip_width_percent",
        &serde_json::json!(clamped as u64),
    )?;
    Ok(clamped)
}

fn store_plugin_scan_paths_at(path: &Path, paths: &[String]) -> std::io::Result<()> {
    merge_key(
        path,
        "plugin_scan_paths",
        &serde_json::json!(normalize_plugin_scan_paths(paths)),
    )
}

fn store_undo_max_depth_at(path: &Path, depth: usize) -> std::io::Result<usize> {
    let clamped = clamp_undo_max_depth(Some(depth as u64));
    merge_key(path, "undo_max_depth", &serde_json::json!(clamped as u64))?;
    Ok(clamped)
}

fn store_autosave_interval_secs_at(path: &Path, secs: u64) -> std::io::Result<u64> {
    let clamped = clamp_autosave_interval_secs(Some(secs));
    merge_key(path, "autosave_interval_secs", &serde_json::json!(clamped))?;
    Ok(clamped)
}

fn store_rip_tail_index_at(path: &Path, index: u32) -> std::io::Result<u32> {
    let clamped = clamp_tail_index(Some(u64::from(index)), RIP_TAIL_INDEX_DEFAULT);
    merge_key(path, "rip_tail_index", &serde_json::json!(clamped as u64))?;
    Ok(clamped)
}

fn store_freeze_tail_index_at(path: &Path, index: u32) -> std::io::Result<u32> {
    let clamped = clamp_tail_index(Some(u64::from(index)), FREEZE_TAIL_INDEX_DEFAULT);
    merge_key(
        path,
        "freeze_tail_index",
        &serde_json::json!(clamped as u64),
    )?;
    Ok(clamped)
}

fn store_freeze_wet_at(path: &Path, freeze_wet: bool) -> std::io::Result<()> {
    merge_key(path, "freeze_wet", &serde_json::Value::Bool(freeze_wet))
}

/// Full-snapshot writer kept as the seam for the pre-existing
/// round-trip tests below: it writes every `Preferences` key (values
/// clamped/normalized by the per-key writers) from the given snapshot.
/// Production persist-first helpers must not use it — each writes only
/// its own key — since a caller holding a snapshot would overwrite a
/// concurrent writer's newer values with stale ones.
#[cfg(test)]
fn store_at(path: &Path, preferences: &Preferences) -> std::io::Result<()> {
    store_focus_mode_at(path, preferences.focus_mode)?;
    store_mixer_show_hidden_at(path, preferences.mixer_show_hidden)?;
    store_mixer_strip_width_percent_at(
        path,
        clamp_mixer_strip_width_percent(preferences.mixer_strip_width_percent),
    )?;
    store_plugin_scan_paths_at(path, &preferences.plugin_scan_paths)?;
    store_undo_max_depth_at(path, clamp_undo_max_depth(preferences.undo_max_depth))?;
    store_autosave_interval_secs_at(
        path,
        clamp_autosave_interval_secs(preferences.autosave_interval_secs),
    )?;
    store_rip_tail_index_at(
        path,
        clamp_tail_index(preferences.rip_tail_index, RIP_TAIL_INDEX_DEFAULT),
    )?;
    store_freeze_tail_index_at(
        path,
        clamp_tail_index(preferences.freeze_tail_index, FREEZE_TAIL_INDEX_DEFAULT),
    )?;
    store_freeze_wet_at(path, preferences.freeze_wet)?;
    Ok(())
}

/// Trims, drops empty/oversized/NUL-bearing entries, and de-duplicates
/// while preserving first-seen order — the one normalization both the
/// store and the Plugin Manager card's add/remove edits share.
pub(crate) fn normalize_plugin_scan_paths(paths: &[String]) -> Vec<String> {
    let mut normalized: Vec<String> = Vec::new();
    for path in paths {
        let path = path.trim();
        if path.is_empty() || path.len() > 4096 || path.contains('\0') {
            continue;
        }
        if !normalized.iter().any(|seen| seen == path) {
            normalized.push(path.to_owned());
        }
    }
    normalized
}

/// Appends one candidate folder, returning `None` when it is invalid or
/// already listed (the card surfaces that as a rejection, never a
/// duplicate row).
pub(crate) fn append_plugin_scan_path(paths: &[String], candidate: &str) -> Option<Vec<String>> {
    let normalized = normalize_plugin_scan_paths(&[candidate.to_owned()]);
    let candidate = normalized.into_iter().next()?;
    if paths.iter().any(|seen| seen.trim() == candidate) {
        return None;
    }
    let mut next = normalize_plugin_scan_paths(paths);
    next.push(candidate);
    Some(next)
}

pub(crate) fn load_focus_mode() -> bool {
    load().focus_mode
}

pub(crate) fn load_mixer_show_hidden() -> bool {
    load().mixer_show_hidden
}

pub(crate) fn load_mixer_strip_width_percent() -> u32 {
    clamp_mixer_strip_width_percent(load().mixer_strip_width_percent)
}

/// Persist-first toggles: each store merges only its own key into the
/// current document (no snapshot load, so a concurrent writer's newer
/// values for other keys survive), and the mirror in the app moves only
/// when the store reports success — see `toggle_focus_mode_action`.
pub(crate) fn store_focus_mode(focus_mode: bool) -> std::io::Result<()> {
    store_focus_mode_at(&settings_path_required()?, focus_mode)
}

pub(crate) fn store_mixer_show_hidden(mixer_show_hidden: bool) -> std::io::Result<()> {
    store_mixer_show_hidden_at(&settings_path_required()?, mixer_show_hidden)
}

/// Persist-first twin of [`store_undo_max_depth`] for the strip width;
/// reports the clamped value actually stored.
pub(crate) fn store_mixer_strip_width_percent(percent: u32) -> std::io::Result<u32> {
    store_mixer_strip_width_percent_at(&settings_path_required()?, percent)
}

pub(crate) fn load_plugin_scan_paths() -> Vec<String> {
    normalize_plugin_scan_paths(&load().plugin_scan_paths)
}

/// Persist-first like the toggles above: merges only the scan-path
/// list key (normalized at write), and reports failure so the card
/// can keep its painted list untouched.
pub(crate) fn store_plugin_scan_paths(paths: &[String]) -> std::io::Result<()> {
    store_plugin_scan_paths_at(&settings_path_required()?, paths)
}

pub(crate) fn load_undo_max_depth() -> usize {
    clamp_undo_max_depth(load().undo_max_depth)
}

/// Timed-autosave interval in seconds (`0` = off); see
/// [`clamp_autosave_interval_secs`] for the missing/clamp rules.
pub(crate) fn load_autosave_interval_secs() -> u64 {
    clamp_autosave_interval_secs(load().autosave_interval_secs)
}

/// Persist-first like the toggles above, but reports the clamped value
/// actually stored so the settings card mirrors (and applies live to
/// the engine) exactly what a restart would read back.
pub(crate) fn store_undo_max_depth(depth: usize) -> std::io::Result<usize> {
    store_undo_max_depth_at(&settings_path_required()?, depth)
}

/// Persist-first twin of [`store_undo_max_depth`] for the autosave
/// interval (`0` = off); reports the clamped value actually stored.
pub(crate) fn store_autosave_interval_secs(secs: u64) -> std::io::Result<u64> {
    store_autosave_interval_secs_at(&settings_path_required()?, secs)
}

/// Persisted Render-in-Place tail index (missing → default 1s).
pub(crate) fn load_rip_tail_index() -> u32 {
    clamp_tail_index(load().rip_tail_index, RIP_TAIL_INDEX_DEFAULT)
}

/// Persisted freeze tail index (missing → default 2s, the historical
/// freeze tail). The render/freeze thread-local selections seed from
/// these on first use per core and persist best-effort on cycle.
pub(crate) fn load_freeze_tail_index() -> u32 {
    clamp_tail_index(load().freeze_tail_index, FREEZE_TAIL_INDEX_DEFAULT)
}

/// Persisted freeze wet/dry choice (missing → DRY, the historical
/// pre-strip capture). The freeze thread-local selection seeds from
/// this on first use per core and persists best-effort on cycle,
/// like the freeze tail above.
pub(crate) fn load_freeze_wet() -> bool {
    load().freeze_wet
}

pub(crate) fn store_rip_tail_index(index: u32) -> std::io::Result<u32> {
    store_rip_tail_index_at(&settings_path_required()?, index)
}

pub(crate) fn store_freeze_tail_index(index: u32) -> std::io::Result<u32> {
    store_freeze_tail_index_at(&settings_path_required()?, index)
}

pub(crate) fn store_freeze_wet(freeze_wet: bool) -> std::io::Result<()> {
    store_freeze_wet_at(&settings_path_required()?, freeze_wet)
}

#[cfg(test)]
static TEST_CONFIG_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Serializes tests that mutate process-global environment variables
/// (`HIRARI_CONFIG_DIR`, `HIRARI_PLUGIN_PATHS`, log/audit dirs) or
/// persist into the shared preference store, so a parallel test never
/// reads another test's temporary configuration mid-flight.
#[cfg(test)]
pub(crate) fn lock_config_env() -> std::sync::MutexGuard<'static, ()> {
    TEST_CONFIG_ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Test-scoped isolated configuration directory: holds the shared env
/// lock for its lifetime, points `HIRARI_CONFIG_DIR` at a fresh temp
/// folder, and restores the previous value (and removes the folder)
/// on drop — including on panic.
#[cfg(test)]
pub(crate) struct IsolatedConfigEnv {
    previous: Option<std::ffi::OsString>,
    root: PathBuf,
    _guard: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl IsolatedConfigEnv {
    pub(crate) fn enter(tag: &str) -> Self {
        let guard = lock_config_env();
        let previous = std::env::var_os("HIRARI_CONFIG_DIR");
        let root = std::env::temp_dir().join(format!(
            "hirari-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let config = root.join("config");
        fs::create_dir_all(&config).expect("isolated config dir must create");
        std::env::set_var("HIRARI_CONFIG_DIR", &config);
        Self {
            previous,
            root,
            _guard: guard,
        }
    }
}

#[cfg(test)]
impl Drop for IsolatedConfigEnv {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var("HIRARI_CONFIG_DIR", value),
            None => std::env::remove_var("HIRARI_CONFIG_DIR"),
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_directory(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp_id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "hirari-preferences-{label}-{}-{nonce}-{temp_id}",
            std::process::id()
        ))
    }

    #[test]
    fn store_at_preserves_unrelated_keys_and_leaves_no_temporary_file() {
        let root = test_directory("preserve");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            serde_json::json!({
                "recent_project_paths": ["/tmp/example.hirari"],
                "audio_library_path": "/tmp/audio",
                "custom": { "keep": true }
            })
            .to_string(),
        )
        .unwrap();

        store_at(
            &path,
            &Preferences {
                focus_mode: true,
                mixer_show_hidden: true,
                mixer_strip_width_percent: None,
                plugin_scan_paths: vec!["/extra/plugins".to_owned()],
                undo_max_depth: None,
                autosave_interval_secs: None,
                rip_tail_index: None,
                freeze_tail_index: None,
                freeze_wet: false,
            },
        )
        .unwrap();

        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["focus_mode"], true);
        assert_eq!(stored["mixer_show_hidden"], true);
        assert_eq!(stored["mixer_strip_width_percent"], 100);
        assert_eq!(
            stored["plugin_scan_paths"],
            serde_json::json!(["/extra/plugins"])
        );
        assert_eq!(stored["recent_project_paths"][0], "/tmp/example.hirari");
        assert_eq!(stored["audio_library_path"], "/tmp/audio");
        assert_eq!(stored["custom"]["keep"], true);
        // The depth/interval keys land normalized even from a
        // `Preferences` that never set them (missing → defaults).
        assert_eq!(stored["undo_max_depth"], 128);
        assert_eq!(stored["autosave_interval_secs"], 300);
        assert!(!fs::read_dir(path.parent().unwrap())
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".project-path-")));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn store_at_rejects_non_object_settings_without_replacing_them() {
        let root = test_directory("invalid");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[]").unwrap();

        let error = store_at(
            &path,
            &Preferences {
                focus_mode: true,
                mixer_show_hidden: false,
                mixer_strip_width_percent: None,
                plugin_scan_paths: Vec::new(),
                undo_max_depth: None,
                autosave_interval_secs: None,
                rip_tail_index: None,
                freeze_tail_index: None,
                freeze_wet: false,
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&path).unwrap(), "[]");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mixer_show_hidden_round_trips_without_clobbering_focus_mode() {
        let root = test_directory("mixer-visibility");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        // Defaults: both toggles off on a missing document.
        assert_eq!(
            load_at(&path),
            Preferences {
                focus_mode: false,
                mixer_show_hidden: false,
                mixer_strip_width_percent: None,
                plugin_scan_paths: Vec::new(),
                undo_max_depth: None,
                autosave_interval_secs: None,
                rip_tail_index: None,
                freeze_tail_index: None,
                freeze_wet: false,
            }
        );

        // Storing one key preserves the other, in both directions (the
        // per-key persist-first toggles write only their own key).
        // The depth/interval keys persist normalized defaults alongside.
        store_at(
            &path,
            &Preferences {
                focus_mode: true,
                mixer_show_hidden: false,
                mixer_strip_width_percent: None,
                plugin_scan_paths: Vec::new(),
                undo_max_depth: None,
                autosave_interval_secs: None,
                rip_tail_index: None,
                freeze_tail_index: None,
                freeze_wet: false,
            },
        )
        .unwrap();
        let mut preferences = load_at(&path);
        preferences.mixer_show_hidden = true;
        store_at(&path, &preferences).unwrap();
        assert_eq!(
            load_at(&path),
            Preferences {
                focus_mode: true,
                mixer_show_hidden: true,
                mixer_strip_width_percent: Some(100),
                plugin_scan_paths: Vec::new(),
                undo_max_depth: Some(128),
                autosave_interval_secs: Some(300),
                rip_tail_index: Some(1),
                freeze_tail_index: Some(2),
                freeze_wet: false,
            }
        );

        preferences = load_at(&path);
        preferences.focus_mode = false;
        store_at(&path, &preferences).unwrap();
        assert_eq!(
            load_at(&path),
            Preferences {
                focus_mode: false,
                mixer_show_hidden: true,
                mixer_strip_width_percent: Some(100),
                plugin_scan_paths: Vec::new(),
                undo_max_depth: Some(128),
                autosave_interval_secs: Some(300),
                rip_tail_index: Some(1),
                freeze_tail_index: Some(2),
                freeze_wet: false,
            }
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn tail_indices_round_trip_and_clamp() {
        let root = test_directory("tails");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Missing keys read back as the historical defaults.
        assert_eq!(clamp_tail_index(load_at(&path).rip_tail_index, 1), 1);
        assert_eq!(clamp_tail_index(load_at(&path).freeze_tail_index, 2), 2);
        // Out-of-range stored values clamp into the six-entry list.
        store_at(
            &path,
            &Preferences {
                rip_tail_index: Some(99),
                freeze_tail_index: Some(0),
                ..Preferences::default()
            },
        )
        .unwrap();
        let stored = load_at(&path);
        assert_eq!(stored.rip_tail_index, Some(5));
        assert_eq!(stored.freeze_tail_index, Some(0));
        assert_eq!(clamp_tail_index(stored.rip_tail_index, 1), 5);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn freeze_wet_round_trips_without_clobbering_other_keys() {
        let root = test_directory("freeze-wet");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Missing key reads back as DRY (false).
        assert!(!load_at(&path).freeze_wet);
        // The per-key writer stores only its own key.
        store_freeze_wet_at(&path, true).unwrap();
        assert!(load_at(&path).freeze_wet);
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["freeze_wet"], true);
        assert!(stored.get("rip_tail_index").is_none());
        assert!(stored.get("freeze_tail_index").is_none());
        store_freeze_wet_at(&path, false).unwrap();
        assert!(!load_at(&path).freeze_wet);
        // The full-snapshot writer carries the key too.
        store_at(
            &path,
            &Preferences {
                freeze_wet: true,
                ..Preferences::default()
            },
        )
        .unwrap();
        assert!(load_at(&path).freeze_wet);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn plugin_scan_paths_round_trip_normalize_and_preserve_other_keys() {
        let root = test_directory("plugin-scan-paths");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            serde_json::json!({
                "focus_mode": true,
                "recent_project_paths": ["/tmp/example.hirari"]
            })
            .to_string(),
        )
        .unwrap();

        // Append helper: trims, rejects duplicates and empties.
        let current = load_at(&path).plugin_scan_paths;
        let added =
            append_plugin_scan_path(&current, "  /extra/plugins  ").expect("a fresh path appends");
        assert_eq!(added, vec!["/extra/plugins".to_owned()]);
        assert_eq!(append_plugin_scan_path(&added, "/extra/plugins"), None);
        assert_eq!(append_plugin_scan_path(&added, "   "), None);
        assert_eq!(append_plugin_scan_path(&added, "/bad\u{0}path"), None);

        // Persist-first store of the list preserves unrelated keys.
        let mut preferences = load_at(&path);
        preferences.plugin_scan_paths = added.clone();
        store_at(&path, &preferences).unwrap();
        assert_eq!(load_at(&path).plugin_scan_paths, added);
        assert_eq!(load_at(&path).focus_mode, true);
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["recent_project_paths"][0], "/tmp/example.hirari");

        // Removal persists an empty list (not a missing key), and
        // normalization drops junk already sitting in the document.
        preferences.plugin_scan_paths = Vec::new();
        store_at(&path, &preferences).unwrap();
        assert!(load_at(&path).plugin_scan_paths.is_empty());
        assert_eq!(
            normalize_plugin_scan_paths(&[
                " /a ".to_owned(),
                "/a".to_owned(),
                String::new(),
                "x".repeat(4097),
            ]),
            vec!["/a".to_owned()]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn undo_and_autosave_clamps_cover_missing_off_and_out_of_range() {
        // Missing keys keep the historical defaults (128 / 300s).
        assert_eq!(clamp_undo_max_depth(None), 128);
        assert_eq!(clamp_autosave_interval_secs(None), 300);
        // Undo: below the floor saturates up, above the ceiling down.
        assert_eq!(clamp_undo_max_depth(Some(0)), 8);
        assert_eq!(clamp_undo_max_depth(Some(7)), 8);
        assert_eq!(clamp_undo_max_depth(Some(8)), 8);
        assert_eq!(clamp_undo_max_depth(Some(128)), 128);
        assert_eq!(clamp_undo_max_depth(Some(1024)), 1024);
        assert_eq!(clamp_undo_max_depth(Some(1025)), 1024);
        assert_eq!(clamp_undo_max_depth(Some(u64::MAX)), 1024);
        // Autosave: stored 0 is the meaningful "off", other small values
        // saturate to the enabled floor, huge ones to the ceiling.
        assert_eq!(clamp_autosave_interval_secs(Some(0)), 0);
        assert_eq!(clamp_autosave_interval_secs(Some(1)), 15);
        assert_eq!(clamp_autosave_interval_secs(Some(14)), 15);
        assert_eq!(clamp_autosave_interval_secs(Some(15)), 15);
        assert_eq!(clamp_autosave_interval_secs(Some(300)), 300);
        assert_eq!(clamp_autosave_interval_secs(Some(3600)), 3600);
        assert_eq!(clamp_autosave_interval_secs(Some(3601)), 3600);
        assert_eq!(clamp_autosave_interval_secs(Some(u64::MAX)), 3600);
    }

    #[test]
    fn undo_and_autosave_round_trip_clamped_without_clobbering_other_keys() {
        let root = test_directory("undo-autosave");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            serde_json::json!({
                "focus_mode": true,
                "recent_project_paths": ["/tmp/example.hirari"],
                "undo_max_depth": 4,
                "autosave_interval_secs": 5
            })
            .to_string(),
        )
        .unwrap();

        // Hand-edited out-of-range values read back clamped.
        let loaded = load_at(&path);
        assert_eq!(clamp_undo_max_depth(loaded.undo_max_depth), 8);
        assert_eq!(
            clamp_autosave_interval_secs(loaded.autosave_interval_secs),
            15
        );

        // Persist-first store of in-range values preserves unrelated
        // keys, and a stored 0 autosave survives as "off" (not the
        // 300s default a missing key would give).
        let mut preferences = load_at(&path);
        preferences.undo_max_depth = Some(256);
        preferences.autosave_interval_secs = Some(0);
        store_at(&path, &preferences).unwrap();
        let loaded = load_at(&path);
        assert_eq!(loaded.undo_max_depth, Some(256));
        assert_eq!(loaded.autosave_interval_secs, Some(0));
        assert_eq!(clamp_undo_max_depth(loaded.undo_max_depth), 256);
        assert_eq!(
            clamp_autosave_interval_secs(loaded.autosave_interval_secs),
            0
        );
        assert!(loaded.focus_mode);
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["recent_project_paths"][0], "/tmp/example.hirari");
        assert_eq!(stored["undo_max_depth"], 256);
        assert_eq!(stored["autosave_interval_secs"], 0);

        // Storing an out-of-range depth through `store_at` normalizes
        // it in the document rather than round-tripping the raw value.
        preferences.undo_max_depth = Some(1_000_000);
        preferences.autosave_interval_secs = Some(9_999);
        store_at(&path, &preferences).unwrap();
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["undo_max_depth"], 1024);
        assert_eq!(stored["autosave_interval_secs"], 3600);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mixer_strip_width_round_trips_clamped_without_clobbering_other_keys() {
        // Missing key keeps the historical default (100 = auto-fit).
        assert_eq!(clamp_mixer_strip_width_percent(None), 100);
        assert_eq!(clamp_mixer_strip_width_percent(Some(0)), 60);
        assert_eq!(clamp_mixer_strip_width_percent(Some(60)), 60);
        assert_eq!(clamp_mixer_strip_width_percent(Some(100)), 100);
        assert_eq!(clamp_mixer_strip_width_percent(Some(180)), 180);
        assert_eq!(clamp_mixer_strip_width_percent(Some(u64::MAX)), 180);

        let root = test_directory("strip-width");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            serde_json::json!({
                "focus_mode": true,
                "recent_project_paths": ["/tmp/example.hirari"]
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            clamp_mixer_strip_width_percent(load_at(&path).mixer_strip_width_percent),
            100
        );

        // Persist-first store of an in-range value preserves unrelated keys.
        let mut preferences = load_at(&path);
        preferences.mixer_strip_width_percent = Some(140);
        store_at(&path, &preferences).unwrap();
        let loaded = load_at(&path);
        assert_eq!(loaded.mixer_strip_width_percent, Some(140));
        assert_eq!(
            clamp_mixer_strip_width_percent(loaded.mixer_strip_width_percent),
            140
        );
        assert!(loaded.focus_mode);
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["recent_project_paths"][0], "/tmp/example.hirari");
        assert_eq!(stored["mixer_strip_width_percent"], 140);

        // Out-of-range values land back in range in the document.
        preferences.mixer_strip_width_percent = Some(9_999);
        store_at(&path, &preferences).unwrap();
        assert_eq!(load_at(&path).mixer_strip_width_percent, Some(180));
        preferences.mixer_strip_width_percent = Some(0);
        store_at(&path, &preferences).unwrap();
        assert_eq!(load_at(&path).mixer_strip_width_percent, Some(60));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn single_key_store_preserves_concurrently_written_other_keys() {
        let root = test_directory("concurrent-writers");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            serde_json::json!({
                "focus_mode": false,
                "mixer_strip_width_percent": 100,
                "recent_project_paths": ["/tmp/before.hirari"]
            })
            .to_string(),
        )
        .unwrap();

        // Writer A takes its snapshot — the load point of the old
        // load-then-store shape, after which a concurrent writer's
        // changes were overwritten with these stale values.
        let stale_snapshot = load_at(&path);
        assert!(!stale_snapshot.focus_mode);
        assert_eq!(stale_snapshot.mixer_strip_width_percent, Some(100));

        // Concurrent writer B (a second instance sharing the config
        // dir) changes other keys after A's load — including an
        // out-of-range autosave value A would have normalized to 15
        // had it rewritten its snapshot.
        merge_key(&path, "focus_mode", &serde_json::json!(true)).unwrap();
        merge_key(&path, "undo_max_depth", &serde_json::json!(256)).unwrap();
        merge_key(&path, "autosave_interval_secs", &serde_json::json!(5)).unwrap();
        merge_key(
            &path,
            "recent_project_paths",
            &serde_json::json!(["/tmp/after.hirari"]),
        )
        .unwrap();

        // A stores only its owned key: B's newer values survive, are
        // not rewritten from A's stale snapshot, and keys A never
        // owned stay absent instead of materializing defaults.
        assert_eq!(store_mixer_strip_width_percent_at(&path, 140).unwrap(), 140);
        let loaded = load_at(&path);
        assert_eq!(loaded.mixer_strip_width_percent, Some(140));
        assert!(loaded.focus_mode, "concurrent focus_mode must survive");
        assert_eq!(loaded.undo_max_depth, Some(256));
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["autosave_interval_secs"], 5);
        assert_eq!(stored["recent_project_paths"][0], "/tmp/after.hirari");
        assert!(stored.get("rip_tail_index").is_none());
        assert!(stored.get("plugin_scan_paths").is_none());

        // Reverse direction: B changes the width again, A stores only
        // focus mode, and the newer width survives.
        merge_key(&path, "mixer_strip_width_percent", &serde_json::json!(170)).unwrap();
        store_focus_mode_at(&path, false).unwrap();
        let loaded = load_at(&path);
        assert!(!loaded.focus_mode);
        assert_eq!(loaded.mixer_strip_width_percent, Some(170));
        assert_eq!(loaded.undo_max_depth, Some(256));

        // Clamp-at-write still applies on the owned key, and the
        // reported value is the clamped one callers mirror.
        assert_eq!(
            store_mixer_strip_width_percent_at(&path, 9_999).unwrap(),
            180
        );
        assert_eq!(load_at(&path).mixer_strip_width_percent, Some(180));
        assert_eq!(load_at(&path).undo_max_depth, Some(256));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn single_key_store_rejects_non_object_document_without_replacing_it() {
        let root = test_directory("concurrent-non-object");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[]").unwrap();

        let error = store_mixer_strip_width_percent_at(&path, 140).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&path).unwrap(), "[]");
        fs::remove_dir_all(root).unwrap();
    }
}
