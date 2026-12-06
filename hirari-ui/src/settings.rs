//! Durable audio preferences, stored in Hirari's existing config file.
//!
//! Before this module every restart lost the sample-rate, buffer-size and
//! device choices — a commercial DAW cannot ask its user to re-pick the
//! interface every launch. Settings live in the same
//! `HIRARI_CONFIG_DIR/hirari-ui/project-path.json` document the preference
//! toggles and recent-projects list use (one file, read-modify-write merges),
//! and are applied once at startup:
//!
//! - a stored device UID is matched against the live catalog (runtime device
//!   IDs are handles that change between runs; UIDs are stable endpoints)
//! - a missing/unplugged device falls back to `apply_audio_config` so rate
//!   and buffer preferences still hold
//! - values are re-validated against the exact sets the engine accepts, so a
//!   hand-edited or corrupted file cannot poison the audio config

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The exact sample rates `HirariCore::apply_audio_config` accepts.
pub const SAMPLE_RATES: [u32; 5] = [44_100, 48_000, 88_200, 96_000, 192_000];
/// The exact buffer sizes `HirariCore::apply_audio_config` accepts.
pub const BUFFER_SIZES: [u32; 7] = [32, 64, 128, 256, 512, 1024, 2048];

/// Key inside `project-path.json` holding the audio block.
const AUDIO_KEY: &str = "audio";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AudioSettings {
    pub sample_rate: u32,
    pub buffer_size: u32,
    /// Stable endpoint UID of the last selected device; empty means "no
    /// explicit device choice" (the driver default applies).
    #[serde(default)]
    pub device_uid: String,
    /// Constrain-PDC low-latency monitoring preference, reapplied at
    /// startup after the rate/buffer preferences.
    #[serde(default)]
    pub low_latency_mode: bool,
}

impl AudioSettings {
    /// Mirrors the engine's own validation so a corrupted or hand-edited
    /// settings document is rejected instead of forwarded and rejected
    /// piecemeal by the engine.
    pub fn validate(&self) -> bool {
        SAMPLE_RATES.contains(&self.sample_rate)
            && BUFFER_SIZES.contains(&self.buffer_size)
            && !self.device_uid.contains('\0')
    }
}

/// Hirari's shared config document. Mirrors the resolution order in
/// `ui_shared::preferences` (`HIRARI_CONFIG_DIR`, then XDG/APPDATA/HOME).
fn settings_path() -> PathBuf {
    let base = std::env::var_os("HIRARI_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| {
            std::env::var_os("APPDATA").map(PathBuf::from).or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
            })
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("hirari-ui").join("project-path.json")
}

/// Loads stored audio settings. Any failure (missing file, corrupt JSON,
/// out-of-domain values) yields `None` and logs a warning — startup must
/// proceed with engine defaults, never fail because of preferences.
pub fn load_audio() -> Option<AudioSettings> {
    load_audio_at(&settings_path())
}

/// Path-explicit variant for tests (no environment mutation).
fn load_audio_at(path: &PathBuf) -> Option<AudioSettings> {
    let audio = serde_json::from_str::<serde_json::Value>(
        &std::fs::read_to_string(path).unwrap_or_default(),
    )
    .unwrap_or_else(|_| serde_json::json!({}))
    .get(AUDIO_KEY)?
    .clone();
    let settings = match serde_json::from_value::<AudioSettings>(audio) {
        Ok(settings) => settings,
        Err(error) => {
            log::warn!("audio settings corrupt ({error}); using defaults");
            return None;
        }
    };
    if !settings.validate() {
        log::warn!("audio settings out of range; using defaults");
        return None;
    }
    Some(settings)
}

/// Persists audio settings by merging into the shared config document, so a
/// crash during the write (temp file + rename, provided by
/// `preferences::merge_key`) cannot destroy the recents and toggles that
/// live beside them.
pub fn save_audio(settings: &AudioSettings) -> bool {
    save_audio_at(&settings_path(), settings)
}

fn save_audio_at(path: &PathBuf, settings: &AudioSettings) -> bool {
    if !settings.validate() {
        log::warn!("refusing to persist out-of-range audio settings");
        return false;
    }
    match serde_json::to_value(settings) {
        Ok(value) => match crate::ui_shared::preferences::merge_key(path, AUDIO_KEY, &value) {
            Ok(()) => {
                log::info!("audio settings persisted to {}", path.display());
                true
            }
            Err(error) => {
                log::warn!("audio settings write failed ({}); not persisted", error);
                false
            }
        },
        Err(error) => {
            log::warn!("audio settings serialization failed ({error}); not persisted");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-settings-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn audio_settings_round_trip_inside_the_shared_document() {
        let root = sandbox("round-trip");
        let path = root.join("hirari-ui").join("project-path.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // A sibling key written first must survive the audio merge.
        crate::ui_shared::preferences::merge_key(
            &path,
            "recent_project_paths",
            &serde_json::json!(["/projects/a.hirari"]),
        )
        .unwrap();
        let settings = AudioSettings {
            sample_rate: 96_000,
            buffer_size: 512,
            device_uid: "coreaudio:0x12".to_owned(),
            low_latency_mode: true,
        };
        assert!(save_audio_at(&path, &settings));
        assert_eq!(load_audio_at(&path), Some(settings.clone()));
        let document: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            document.get("recent_project_paths"),
            Some(&serde_json::json!(["/projects/a.hirari"]))
        );
        assert!(path.with_extension("json.tmp").metadata().is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_or_out_of_range_settings_are_rejected_not_applied() {
        let root = sandbox("corrupt");
        let path = root.join("hirari-ui").join("project-path.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            br#"{"audio":{"sample_rate":123456,"buffer_size":7}}"#,
        )
        .unwrap();
        assert!(load_audio_at(&path).is_none(), "out-of-range values refuse");
        std::fs::write(&path, br#"{"audio":[1,2,3]}"#).unwrap();
        assert!(load_audio_at(&path).is_none(), "wrong shape refuses");
        std::fs::write(&path, b"{ not json").unwrap();
        assert!(load_audio_at(&path).is_none(), "corrupt document refuses");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn save_refuses_invalid_values_instead_of_poisoning_the_file() {
        let root = sandbox("refuse");
        let path = root.join("hirari-ui").join("project-path.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let bad = AudioSettings {
            sample_rate: 7,
            buffer_size: 3,
            device_uid: String::new(),
            low_latency_mode: false,
        };
        assert!(!save_audio_at(&path, &bad));
        assert!(
            std::fs::read_to_string(&path).is_err(),
            "no file must appear"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
