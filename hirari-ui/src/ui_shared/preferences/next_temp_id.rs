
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
