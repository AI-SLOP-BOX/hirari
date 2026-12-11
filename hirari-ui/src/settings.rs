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

use hirari_core_bridge::sync_transport::{
    MidiClockPreferences, SyncProjectSettings, SyncProtocol, SyncSource, TimecodeLockPreferences,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The exact sample rates `HirariCore::apply_audio_config` accepts.
pub const SAMPLE_RATES: [u32; 5] = [44_100, 48_000, 88_200, 96_000, 192_000];
/// The exact buffer sizes `HirariCore::apply_audio_config` accepts.
pub const BUFFER_SIZES: [u32; 7] = [32, 64, 128, 256, 512, 1024, 2048];

/// Key inside `project-path.json` holding the audio block.
const AUDIO_KEY: &str = "audio";

/// Key inside `project-path.json` holding the persisted external-sync
/// settings block (`SyncProjectSettings` JSON). The block is a
/// sibling of the audio block, not a field of it, so the whole-block
/// audio rewrites in the AUDIO card never need to preserve it.
const SYNC_KEY: &str = "external_sync";

/// Record count-in bars stored before this preference existed; matches
/// the session default the transport recording start has always used.
const fn default_precount_bars() -> u32 {
    1
}

/// Record pre-roll bars stored before this preference existed. Pre-roll
/// is an opt-in context span, so the historical behavior (transport
/// starts exactly at the record/punch-in position) is zero bars.
const fn default_preroll_bars() -> u32 {
    0
}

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
    /// Bars of metronome count-in before a record start (0 disables it,
    /// 1..=4). Documents written before this field existed load as 1,
    /// the transport's long-standing session default.
    #[serde(default = "default_precount_bars")]
    pub precount_bars: u32,
    /// Bars of transport pre-roll before a punch-in / record start
    /// (0 disables it, 1..=4): playback rolls from this many bars
    /// before the capture anchor while capture stays disarmed until
    /// the anchor. Documents written before this field existed load
    /// as 0, the historical no-pre-roll behavior.
    #[serde(default = "default_preroll_bars")]
    pub preroll_bars: u32,
}

impl AudioSettings {
    /// Mirrors the engine's own validation so a corrupted or hand-edited
    /// settings document is rejected instead of forwarded and rejected
    /// piecemeal by the engine.
    pub fn validate(&self) -> bool {
        SAMPLE_RATES.contains(&self.sample_rate)
            && BUFFER_SIZES.contains(&self.buffer_size)
            && !self.device_uid.contains('\0')
            && self.precount_bars <= 4
            && self.preroll_bars <= 4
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

/// Persists only the record count-in length, preserving every other
/// stored audio preference (device, rate, buffer, low-latency). Bars are
/// clamped to the selector's 0..=4 domain; with no valid stored block a
/// defaults block (48 kHz / 256 spl, the engine startup defaults) is
/// written so the preference still sticks.
pub fn save_precount_bars(precount_bars: u32) -> bool {
    save_precount_bars_at(&settings_path(), precount_bars)
}

fn save_precount_bars_at(path: &PathBuf, precount_bars: u32) -> bool {
    let precount_bars = precount_bars.min(4);
    let mut settings = load_audio_at(path).unwrap_or_else(|| AudioSettings {
        sample_rate: 48_000,
        buffer_size: 256,
        device_uid: String::new(),
        low_latency_mode: false,
        precount_bars,
        preroll_bars: default_preroll_bars(),
    });
    settings.precount_bars = precount_bars;
    save_audio_at(path, &settings)
}

/// Persists only the record pre-roll length, preserving every other
/// stored audio preference (device, rate, buffer, low-latency,
/// count-in). Bars are clamped to the selector's 0..=4 domain; with
/// no valid stored block a defaults block (48 kHz / 256 spl, the
/// engine startup defaults) is written so the preference still sticks.
pub fn save_preroll_bars(preroll_bars: u32) -> bool {
    save_preroll_bars_at(&settings_path(), preroll_bars)
}

fn save_preroll_bars_at(path: &PathBuf, preroll_bars: u32) -> bool {
    let preroll_bars = preroll_bars.min(4);
    let mut settings = load_audio_at(path).unwrap_or_else(|| AudioSettings {
        sample_rate: 48_000,
        buffer_size: 256,
        device_uid: String::new(),
        low_latency_mode: false,
        precount_bars: default_precount_bars(),
        preroll_bars,
    });
    settings.preroll_bars = preroll_bars;
    save_audio_at(path, &settings)
}

/// The external-sync settings in effect when nothing valid is
/// stored: internal MIDI clock, disabled, broadcast MMC id, and the
/// host auto-detect timecode preferences (nominal 30 with wire-rate
/// adoption) — exactly the values the legacy AUDIO-card route has
/// always implied, so absent settings keep today's behavior.
pub fn default_external_sync_settings() -> SyncProjectSettings {
    SyncProjectSettings {
        source: SyncSource::Internal,
        protocol: SyncProtocol::MidiClock,
        enabled: false,
        timecode: TimecodeLockPreferences::host_auto_detect(),
        midi_clock: MidiClockPreferences {
            follows_project_position: false,
            always_send_start: false,
            send_clock_in_stop: false,
        },
        midi_destinations: Vec::new(),
        mmc_device_id: 0x7f,
    }
}

/// Loads stored external-sync settings. An absent file or an absent
/// `external_sync` block yields `None` quietly (no settings were ever
/// stored, so there is nothing to warn about); present-but-unreadable
/// or corrupt content — an unparseable document, a non-object
/// document, a corrupt block, or values failing the settings' own
/// validation — also yields `None` but logs a warning, so a stored
/// configuration silently vanishing at startup is visible in the log
/// instead of looking like the user never saved it. Callers fall back
/// to [`default_external_sync_settings`] / the auto-detect route,
/// never fail because of preferences.
pub fn load_external_sync() -> Option<SyncProjectSettings> {
    load_external_sync_at(&settings_path())
}

/// Classifies a present settings document for the external-sync block:
/// `Ok(Some(block))` when the block is present, `Ok(None)` when a
/// valid object document carries no block (quiet absent), and
/// `Err(reason)` when the present content is corrupt (unparseable or
/// not an object) and must be warned about. Split out of
/// [`load_external_sync_at`] so the warn/quiet distinction is testable
/// without capturing the process-global log.
fn classify_external_sync_document(text: &str) -> Result<Option<serde_json::Value>, String> {
    let document: serde_json::Value =
        serde_json::from_str(text).map_err(|error| error.to_string())?;
    if !document.is_object() {
        return Err("document is not an object".to_owned());
    }
    Ok(document.get(SYNC_KEY).cloned())
}

/// Signature of the shared settings file for paint-cache invalidation
/// (modification time + length; `None` when the file is absent or its
/// metadata is unavailable). The AUDIO card's FPS paint hint re-reads
/// the stored settings only when this signature changes, so an
/// external edit is adopted on the next paint while an unchanged
/// (including corrupt) file is not re-parsed — or re-warned — every
/// frame.
pub(crate) fn external_sync_file_signature() -> Option<(std::time::SystemTime, u64)> {
    let metadata = std::fs::metadata(settings_path()).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

fn load_external_sync_at(path: &PathBuf) -> Option<SyncProjectSettings> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        // Absent file: no settings were ever stored — quiet.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            log::warn!("external sync settings unreadable ({error}); using defaults");
            return None;
        }
    };
    let block = match classify_external_sync_document(&text) {
        Ok(Some(block)) => block,
        // Valid document without the block: absent settings — quiet.
        Ok(None) => return None,
        Err(error) => {
            log::warn!("external sync settings corrupt ({error}); using defaults");
            return None;
        }
    };
    match SyncProjectSettings::from_json(&block.to_string()) {
        Ok(settings) => Some(settings),
        Err(error) => {
            log::warn!("external sync settings corrupt ({error}); using defaults");
            None
        }
    }
}

/// Persists external-sync settings by merging the `external_sync`
/// block into the shared config document, preserving every other
/// key (recents, toggles, the audio block). Invalid settings are
/// refused (the settings' own `to_json` validation), mirroring
/// [`save_audio`].
pub fn save_external_sync(settings: &SyncProjectSettings) -> bool {
    save_external_sync_at(&settings_path(), settings)
}

fn save_external_sync_at(path: &PathBuf, settings: &SyncProjectSettings) -> bool {
    let json = match settings.to_json() {
        Ok(json) => json,
        Err(error) => {
            log::warn!("refusing to persist invalid external sync settings ({error})");
            return false;
        }
    };
    let value: serde_json::Value = match serde_json::from_str(&json) {
        Ok(value) => value,
        Err(error) => {
            log::warn!("external sync settings serialization failed ({error}); not persisted");
            return false;
        }
    };
    match crate::ui_shared::preferences::merge_key(path, SYNC_KEY, &value) {
        Ok(()) => {
            log::info!("external sync settings persisted to {}", path.display());
            true
        }
        Err(error) => {
            log::warn!(
                "external sync settings write failed ({}); not persisted",
                error
            );
            false
        }
    }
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
            precount_bars: 3,
            preroll_bars: 2,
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
    fn precount_bars_round_trip_defaults_to_one_and_preserves_siblings() {
        let root = sandbox("precount");
        let path = root.join("hirari-ui").join("project-path.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // A document written before precount_bars existed loads as the
        // session default of one bar, not zero (which would silently
        // disable a count-in the user never turned off).
        std::fs::write(
            &path,
            br#"{"audio":{"sample_rate":48000,"buffer_size":256,"low_latency_mode":true}}"#,
        )
        .unwrap();
        let legacy = load_audio_at(&path).expect("legacy document must load");
        assert_eq!(legacy.precount_bars, 1);
        assert!(legacy.low_latency_mode);

        // The count-in-only save clamps to the 0..=4 domain and keeps
        // the sibling preferences untouched.
        assert!(save_precount_bars_at(&path, 9));
        let stored = load_audio_at(&path).expect("stored settings must load");
        assert_eq!(stored.precount_bars, 4);
        assert_eq!(stored.sample_rate, 48_000);
        assert!(stored.low_latency_mode);

        assert!(save_precount_bars_at(&path, 0));
        assert_eq!(load_audio_at(&path).unwrap().precount_bars, 0);

        // Out-of-domain values poison the whole block, mirroring the
        // sample-rate/buffer validation (never partially applied).
        let bad = AudioSettings {
            precount_bars: 5,
            ..stored
        };
        assert!(!save_audio_at(&path, &bad));
        assert_eq!(load_audio_at(&path).unwrap().precount_bars, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn preroll_bars_round_trip_defaults_to_zero_and_preserves_siblings() {
        let root = sandbox("preroll");
        let path = root.join("hirari-ui").join("project-path.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // A document written before preroll_bars existed loads as zero
        // (no pre-roll), the behavior every transport start used to have.
        std::fs::write(
            &path,
            br#"{"audio":{"sample_rate":48000,"buffer_size":256,"precount_bars":3,"low_latency_mode":true}}"#,
        )
        .unwrap();
        let legacy = load_audio_at(&path).expect("legacy document must load");
        assert_eq!(legacy.preroll_bars, 0);
        assert_eq!(legacy.precount_bars, 3);
        assert!(legacy.low_latency_mode);

        // The pre-roll-only save clamps to the 0..=4 domain and keeps
        // the sibling preferences untouched.
        assert!(save_preroll_bars_at(&path, 9));
        let stored = load_audio_at(&path).expect("stored settings must load");
        assert_eq!(stored.preroll_bars, 4);
        assert_eq!(stored.precount_bars, 3);
        assert_eq!(stored.sample_rate, 48_000);
        assert!(stored.low_latency_mode);

        assert!(save_preroll_bars_at(&path, 2));
        assert_eq!(load_audio_at(&path).unwrap().preroll_bars, 2);
        assert!(save_preroll_bars_at(&path, 0));
        assert_eq!(load_audio_at(&path).unwrap().preroll_bars, 0);

        // Out-of-domain values poison the whole block, mirroring the
        // count-in validation (never partially applied).
        let bad = AudioSettings {
            preroll_bars: 5,
            ..stored
        };
        assert!(!save_audio_at(&path, &bad));
        assert_eq!(load_audio_at(&path).unwrap().preroll_bars, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn stored_sync_settings(project_fps: u8) -> SyncProjectSettings {
        SyncProjectSettings {
            source: SyncSource::MidiPort(1),
            protocol: SyncProtocol::Mtc,
            enabled: true,
            timecode: TimecodeLockPreferences {
                lock_frames: 3,
                drop_out_frames: 10,
                inhibit_restart_ms: 500,
                auto_detect_frame_rate: false,
                project_fps,
            },
            midi_clock: MidiClockPreferences {
                follows_project_position: false,
                always_send_start: false,
                send_clock_in_stop: false,
            },
            midi_destinations: Vec::new(),
            mmc_device_id: 7,
        }
    }

    #[test]
    fn external_sync_settings_round_trip_inside_the_shared_document() {
        let root = sandbox("sync-round-trip");
        let path = root.join("hirari-ui").join("project-path.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Absent settings (no file / no block) load as None; callers
        // fall back to the auto-detect defaults.
        assert!(load_external_sync_at(&path).is_none());
        // Sibling keys written first must survive the sync merge.
        crate::ui_shared::preferences::merge_key(
            &path,
            "recent_project_paths",
            &serde_json::json!(["/projects/a.hirari"]),
        )
        .unwrap();
        assert!(save_audio_at(
            &path,
            &AudioSettings {
                sample_rate: 48_000,
                buffer_size: 256,
                device_uid: String::new(),
                low_latency_mode: false,
                precount_bars: 1,
                preroll_bars: 0,
            }
        ));
        assert!(load_external_sync_at(&path).is_none(), "no sync block yet");

        let settings = stored_sync_settings(29);
        assert!(save_external_sync_at(&path, &settings));
        assert_eq!(load_external_sync_at(&path), Some(settings.clone()));
        let document: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(document["external_sync"]["timecode"]["project_fps"], 29);
        assert_eq!(
            document["external_sync"]["timecode"]["auto_detect_frame_rate"],
            false
        );
        assert_eq!(document["external_sync"]["mmc_device_id"], 7);
        assert_eq!(document["external_sync"]["enabled"], true);
        assert_eq!(
            document.get("recent_project_paths"),
            Some(&serde_json::json!(["/projects/a.hirari"]))
        );
        assert_eq!(
            document["audio"]["sample_rate"], 48_000,
            "audio block untouched"
        );

        // Invalid settings refuse to persist and leave the stored
        // block (and the whole document) untouched.
        let mut bad = settings.clone();
        bad.mmc_device_id = 0x80;
        assert!(!save_external_sync_at(&path, &bad));
        assert_eq!(load_external_sync_at(&path), Some(settings));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_external_sync_settings_are_rejected_not_applied() {
        let root = sandbox("sync-corrupt");
        let path = root.join("hirari-ui").join("project-path.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let valid = stored_sync_settings(29).to_json().unwrap();
        // Out-of-domain fps, out-of-range MMC id, the invalid
        // enabled-internal+MTC combination, and wrong shape all
        // refuse through the settings' own validation.
        for dot in [("26", "\"project_fps\":29"), ("mmc", "\"mmc_device_id\":7")] {
            let mutated = match dot {
                ("26", needle) => valid.replace(needle, "\"project_fps\":26"),
                _ => valid.replace("\"mmc_device_id\":7", "\"mmc_device_id\":128"),
            };
            std::fs::write(
                &path,
                serde_json::json!({"external_sync": serde_json::from_str::<serde_json::Value>(&mutated).unwrap()})
                    .to_string(),
            )
            .unwrap();
            assert!(
                load_external_sync_at(&path).is_none(),
                "mutated {mutated} must refuse"
            );
        }
        // Enabled Internal + MTC is an invalid combination even
        // though every field is individually in-domain (serialized
        // directly, bypassing the validating `to_json`).
        let mut invalid_combo = stored_sync_settings(29);
        invalid_combo.source = SyncSource::Internal;
        std::fs::write(
            &path,
            serde_json::json!({"external_sync": serde_json::to_value(&invalid_combo).unwrap()})
                .to_string(),
        )
        .unwrap();
        assert!(
            load_external_sync_at(&path).is_none(),
            "invalid combo refuses"
        );
        std::fs::write(&path, br#"{"external_sync":[1,2,3]}"#).unwrap();
        assert!(
            load_external_sync_at(&path).is_none(),
            "wrong shape refuses"
        );
        std::fs::write(&path, b"{ not json").unwrap();
        assert!(
            load_external_sync_at(&path).is_none(),
            "corrupt document refuses"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn absent_external_sync_is_quiet_but_present_corrupt_content_is_flagged() {
        // `load_external_sync_at` warns on exactly the `Err` arm of
        // this classifier (and on unreadable files); there is no
        // log-capture seam in this crate, so the warn/quiet
        // distinction is pinned here at the classifier and the
        // loader's `None` is pinned alongside it.
        let root = sandbox("sync-quiet-vs-corrupt");
        let path = root.join("hirari-ui").join("project-path.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();

        // Absent file: quiet `None`.
        assert!(
            load_external_sync_at(&path).is_none(),
            "absent file refuses"
        );
        // Valid document, absent block: quiet `None`.
        std::fs::write(&path, br#"{"recent_project_paths":["/projects/a.hirari"]}"#).unwrap();
        assert!(
            load_external_sync_at(&path).is_none(),
            "blockless document refuses"
        );
        assert_eq!(
            classify_external_sync_document(&std::fs::read_to_string(&path).unwrap()),
            Ok(None),
            "blockless document classifies quiet"
        );
        // Present block classifies present.
        let present = classify_external_sync_document(r#"{"external_sync":{"enabled":true}}"#)
            .expect("present block classifies");
        assert_eq!(
            present.expect("block is present")["enabled"],
            serde_json::json!(true)
        );

        // Corrupt present content classifies `Err` (the warn arm) and
        // still refuses to load: unparseable JSON, an empty document,
        // and a valid-but-non-object document.
        for corrupt in ["{ not json", "", "[]", "\"just a string\""] {
            assert!(
                classify_external_sync_document(corrupt).is_err(),
                "{corrupt:?} must classify corrupt"
            );
            std::fs::write(&path, corrupt).unwrap();
            assert!(
                load_external_sync_at(&path).is_none(),
                "{corrupt:?} refuses to load"
            );
        }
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
            precount_bars: 1,
            preroll_bars: 0,
        };
        assert!(!save_audio_at(&path, &bad));
        assert!(
            std::fs::read_to_string(&path).is_err(),
            "no file must appear"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
