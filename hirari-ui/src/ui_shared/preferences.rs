//! Minimal user preference toggles shared by the AmeUI surface and any tooling. Reads/writes
//! the same `hirari-ui/project-path.json` settings file the rest of Hirari uses.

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
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            focus_mode: false,
            mixer_show_hidden: false,
        }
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

fn store(preferences: &Preferences) -> std::io::Result<()> {
    let path = settings_path().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Hirari configuration directory is unavailable",
        )
    })?;
    store_at(&path, preferences)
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

fn store_at(path: &Path, preferences: &Preferences) -> std::io::Result<()> {
    merge_key(
        path,
        "focus_mode",
        &serde_json::Value::Bool(preferences.focus_mode),
    )?;
    merge_key(
        path,
        "mixer_show_hidden",
        &serde_json::Value::Bool(preferences.mixer_show_hidden),
    )
}

pub(crate) fn load_focus_mode() -> bool {
    load().focus_mode
}

pub(crate) fn load_mixer_show_hidden() -> bool {
    load().mixer_show_hidden
}

/// Persist-first toggles: each store loads the current document first so
/// writing one key never clobbers the other (the mirror in the app moves
/// only when the store reports success — see `toggle_focus_mode_action`).
pub(crate) fn store_focus_mode(focus_mode: bool) -> std::io::Result<()> {
    let mut preferences = load();
    preferences.focus_mode = focus_mode;
    store(&preferences)
}

pub(crate) fn store_mixer_show_hidden(mixer_show_hidden: bool) -> std::io::Result<()> {
    let mut preferences = load();
    preferences.mixer_show_hidden = mixer_show_hidden;
    store(&preferences)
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
            },
        )
        .unwrap();

        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["focus_mode"], true);
        assert_eq!(stored["mixer_show_hidden"], true);
        assert_eq!(stored["recent_project_paths"][0], "/tmp/example.hirari");
        assert_eq!(stored["audio_library_path"], "/tmp/audio");
        assert_eq!(stored["custom"]["keep"], true);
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
            }
        );

        // Storing one key preserves the other, in both directions (the
        // persist-first toggles load-then-store around exactly this).
        store_at(
            &path,
            &Preferences {
                focus_mode: true,
                mixer_show_hidden: false,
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
            }
        );
        fs::remove_dir_all(root).unwrap();
    }
}
