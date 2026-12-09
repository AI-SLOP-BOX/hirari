/// Cap on manifest entries accepted from one probe document. Real
/// plug-ins report a handful of output buses; anything past this is
/// a malformed probe payload, not a wider instrument.
const MAX_PROBE_OUTPUT_BUSES: usize = 64;

/// Parses the `output_buses` manifest array out of one worker
/// `--params` probe document (the probe consumer for the batch-281
/// discovery field). Malformed entries are skipped, never guessed:
/// a missing/non-array field, non-object entries, and over-long
/// strings yield no buses for that entry. Buses keep probe order;
/// an entry without a numeric `index` uses its array position.
pub(crate) fn parse_plugin_output_buses(
    probe_json: &str,
) -> Vec<crate::project_contracts::PluginOutputBusContract> {
    use crate::project_contracts::PluginOutputBusContract;
    let clean_text = |value: &serde_json::Value, key: &str| -> String {
        let text = value.get(key).and_then(serde_json::Value::as_str).unwrap_or_default();
        text.chars()
            .filter(|character| *character != '\0')
            .take(256)
            .collect::<String>()
            .trim()
            .to_owned()
    };
    let Ok(document) = serde_json::from_str::<serde_json::Value>(probe_json) else {
        return Vec::new();
    };
    let Some(entries) = document.get("output_buses").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    let mut buses = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        if buses.len() >= MAX_PROBE_OUTPUT_BUSES {
            break;
        }
        if !entry.is_object() {
            continue;
        }
        let index = entry
            .get("index")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(position as u32);
        buses.push(PluginOutputBusContract {
            index,
            name: clean_text(entry, "name"),
            channels: entry
                .get("channels")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0),
            layout: clean_text(entry, "layout"),
            speaker_arrangement: entry
                .get("speaker_arrangement")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
            bus_type: clean_text(entry, "bus_type"),
            flags: entry
                .get("flags")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0),
        });
    }
    buses
}

impl HirariCore {
    pub fn openutau_project_state_json(&self) -> String {
        self.openutau_vocals
            .lock()
            .ok()
            .and_then(|state| serde_json::to_string(&*state).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    pub fn installed_plugin_catalog_json(&self) -> String {
        crate::plugin_catalog::json()
    }

    /// Forced rescan twin of the catalog entry above: runs the forced
    /// scan entry point (`scan_with_skipped_count_forced`, which also
    /// records the Plugin Manager registry) and reports the found
    /// count plus how many plugin-shaped candidates were skipped as
    /// unreadable or invalid — the plain catalog JSON carries neither
    /// count. Forced means every binary identity is recomputed from
    /// contents, bypassing the persisted identity cache that normal
    /// scans consult; an explicit rescan never presents a stale hash.
    pub fn rescan_plugins_diagnostic_json(&self) -> String {
        let (plugins, skipped_count) = crate::plugin_catalog::scan_with_skipped_count_forced();
        let plugin_count = plugins.len();
        serde_json::json!({
            "ok": true,
            "operation": "rescan_plugins",
            "plugin_count": plugin_count,
            "skipped_count": skipped_count,
            "plugins": plugins,
        })
        .to_string()
    }

    pub fn set_plugin_favorite_diagnostic_json(&self, id: &str, favorite: bool) -> String {
        match crate::plugin_catalog::set_favorite(id, favorite) {
            Ok(changed) => serde_json::json!({
                "ok": true, "operation": "set_plugin_favorite", "id": id,
                "favorite": favorite, "changed": changed,
            })
            .to_string(),
            Err(error) => serde_json::json!({
                "ok": false, "code": "plugin_favorite_failed", "message": error.to_string(),
            })
            .to_string(),
        }
    }

    pub fn quarantine_plugin_diagnostic_json(&self, path: &str) -> String {
        match crate::plugin_catalog::quarantine_path(path) {
            Ok(plugin) => serde_json::json!({
                "ok": true,
                "operation": "quarantine_plugin",
                "plugin": plugin,
            })
            .to_string(),
            Err(error) => serde_json::json!({
                "ok": false,
                "code": "plugin_quarantine_failed",
                "message": error,
            })
            .to_string(),
        }
    }

    /// Process-wide Plugin Manager registry + quarantine-store
    /// snapshot (blacklisted ids, failed scans, blocklist entries
    /// with reasons, and every quarantined binary hash including
    /// orphans with no catalog row). Cheap in-memory reads only;
    /// never rescans plugin folders.
    pub fn registry_snapshot_json(&self) -> String {
        crate::plugin_catalog::registry_snapshot_value().to_string()
    }

    /// Clear one orphan quarantine entry by binary hash. The
    /// path-based clear cannot reach hashes whose binary is gone;
    /// this is the only store path that can.
    pub fn clear_quarantine_hash_diagnostic_json(&self, binary_hash: &str) -> String {
        match crate::plugin_catalog::clear_quarantine_hash(binary_hash) {
            Ok(cleared) => serde_json::json!({
                "ok": true,
                "operation": "clear_quarantine_hash",
                "binary_hash": binary_hash,
                "cleared": cleared,
            })
            .to_string(),
            Err(error) => serde_json::json!({
                "ok": false,
                "code": "plugin_quarantine_clear_failed",
                "message": error,
            })
            .to_string(),
        }
    }

    /// Clear every store that can block `path`, by path: the
    /// quarantine entry (hash recomputed from the binary itself, no
    /// catalog row required), the fingerprint scan-cache blacklist
    /// entry (via its record-success export, which removes and
    /// persists), and the manager-registry block when the path is
    /// no longer quarantined. Each store reports its own outcome;
    /// `ok` covers the quarantine clear, the admission gate.
    pub fn clear_blocklist_entry_diagnostic_json(&self, path: &str) -> String {
        match crate::plugin_catalog::clear_quarantine_by_path(path) {
            Ok(quarantine_cleared) => {
                let scan_cache_cleared = unsafe {
                    crate::plugin_blacklist::hirari_plugin_scan_cache_record_success(
                        path.as_ptr(),
                        path.len(),
                    )
                };
                let registry_reactivated =
                    crate::plugin_catalog::reactivate_scanned_plugin_by_path(path);
                serde_json::json!({
                    "ok": true,
                    "operation": "clear_blocklist_entry",
                    "path": path,
                    "quarantine_cleared": quarantine_cleared,
                    "scan_cache_cleared": scan_cache_cleared,
                    "registry_reactivated": registry_reactivated,
                })
                .to_string()
            }
            Err(error) => serde_json::json!({
                "ok": false,
                "code": "plugin_quarantine_clear_failed",
                "path": path,
                "message": error,
            })
            .to_string(),
        }
    }

    /// Catalog record for `path` with probe-reported identity
    /// (vendor/version/architecture/bitness) filled from the
    /// worker `--params` probe. The filesystem-only catalog scan
    /// leaves those fields empty/0; this diagnostic is the
    /// probe-consumer surface that populates them.
    pub fn plugin_probe_metadata_diagnostic_json(&self, path: &str) -> String {
        match crate::plugin_catalog::probed_installed_plugin(path) {
            Ok(plugin) => serde_json::json!({
                "ok": true,
                "operation": "plugin_probe_metadata",
                "plugin": plugin,
            })
            .to_string(),
            Err(error) => serde_json::json!({
                "ok": false,
                "code": if error.contains("not in the installed catalog") {
                    "plugin_not_found"
                } else {
                    "plugin_probe_unavailable"
                },
                "path": path,
                "message": error,
            })
            .to_string(),
        }
    }

    /// Runs the one-shot worker probe for `path`, parses its
    /// output-bus manifest, and registers it for hydration. Returns
    /// the manifest (empty when the probe is unavailable or the
    /// format reports no buses — `[]` is the probe's unknown answer,
    /// never a fabricated bus list).
    fn probe_and_register_plugin_output_buses(
        &self,
        path: &str,
    ) -> Vec<crate::project_contracts::PluginOutputBusContract> {
        let buses = crate::plugin_catalog::probe_worker_parameters(path)
            .map(|json| parse_plugin_output_buses(&json))
            .unwrap_or_default();
        crate::project_contracts::register_plugin_output_buses(path, buses.clone());
        buses
    }

    /// Resolves the bundle path of sandbox slot `plugin_index`
    /// (chain index) on `track_id` via the snapshot/path pairing
    /// `sandbox_snapshots` itself uses: snapshots enumerate engine
    /// statuses in the same order `sandbox_plugin_paths` returns
    /// paths, so the snapshot position indexes the path vec.
    fn sandbox_slot_path(&self, track_id: u32, plugin_index: u32) -> Option<String> {
        let snapshots = self.sandbox_snapshots();
        let position = snapshots
            .iter()
            .position(|snapshot| snapshot.track_id == track_id && snapshot.plugin_index == plugin_index)?;
        self.sandbox_plugin_paths().into_iter().nth(position)
    }

    fn plugin_output_buses_diagnostic(&self, track_id: u32, plugin_index: u32, force_probe: bool) -> String {
        let Some(path) = self.sandbox_slot_path(track_id, plugin_index) else {
            return serde_json::json!({
                "ok": false,
                "code": "sandbox_slot_unavailable",
                "track_id": track_id,
                "plugin_index": plugin_index,
                "output_buses": [],
                "routing": "not_yet_routed",
            })
            .to_string();
        };
        let (buses, source) = if !force_probe {
            let registered = crate::project_contracts::plugin_output_buses_for_path(&path);
            if !registered.is_empty() {
                (registered, "cache")
            } else {
                (self.probe_and_register_plugin_output_buses(&path), "probe")
            }
        } else {
            (self.probe_and_register_plugin_output_buses(&path), "probe")
        };
        serde_json::json!({
            "ok": true,
            "source": source,
            "track_id": track_id,
            "plugin_index": plugin_index,
            "path": path,
            "output_buses": buses,
            "routing": "not_yet_routed",
        })
        .to_string()
    }

    /// Output-bus manifest for one sandbox slot: the registered
    /// probe manifest for its binary, probing once on first read.
    /// `routing` stays `not_yet_routed` until the aux-tap wave lands
    /// — the manifest is display/persistence metadata in this wave.
    pub fn plugin_output_buses_diagnostic_json(&self, track_id: u32, plugin_index: u32) -> String {
        self.plugin_output_buses_diagnostic(track_id, plugin_index, false)
    }

    /// Forces a fresh probe for one sandbox slot's output-bus
    /// manifest (the strip's RE-PROBE action) and re-registers it.
    pub fn plugin_output_buses_reprobe_diagnostic_json(
        &self,
        track_id: u32,
        plugin_index: u32,
    ) -> String {
        self.plugin_output_buses_diagnostic(track_id, plugin_index, true)
    }

    pub fn clear_plugin_quarantine_diagnostic_json(&self, path: &str) -> String {
        match crate::plugin_catalog::clear_quarantine_path(path) {
            Ok(plugin) => serde_json::json!({
                "ok": true,
                "operation": "clear_plugin_quarantine",
                "plugin": plugin,
            })
            .to_string(),
            Err(error) => serde_json::json!({
                "ok": false,
                "code": "plugin_quarantine_clear_failed",
                "message": error,
            })
            .to_string(),
        }
    }

    /// Insert a named installed plugin through the same sandbox admission path
    /// used by project hydration. The catalog's worker capability probe is
    /// authoritative: CLAP, AU, and VST3 are only offered when the packaged
    /// worker reports that exact backend as available for this build.
    pub fn add_named_sandboxed_plugin_diagnostic_json(&self, track_id: u32, alias: &str) -> String {
        let Some(plugin) = crate::plugin_catalog::resolve(alias) else {
            return serde_json::json!({"ok":false,"code":"plugin_not_found","alias":alias})
                .to_string();
        };
        if plugin.quarantined {
            return serde_json::json!({
                "ok": false,
                "code": "plugin_quarantined",
                "alias": alias,
                "binary_hash": plugin.binary_hash,
                "path": plugin.path,
            })
            .to_string();
        }
        if plugin.format == "internal" {
            let Some(plugin_type) =
                crate::internal_plugin_catalog::internal_plugin_type(&plugin.path)
            else {
                return serde_json::json!({
                    "ok": false,
                    "code": "unknown_internal_plugin",
                    "path": plugin.path,
                })
                .to_string();
            };
            let result = self.add_plugin_diagnostic_json(track_id, plugin_type);
            return serde_json::json!({
                "plugin": plugin,
                "result": serde_json::from_str::<serde_json::Value>(&result)
                    .unwrap_or_else(|_| serde_json::json!({"ok":false,"code":"invalid_native_result"})),
            }).to_string();
        }
        if !plugin.sandboxed {
            return serde_json::json!({"ok":false,"code":"plugin_format_not_ready","format":plugin.format,"path":plugin.path}).to_string();
        }
        let result = self.add_sandboxed_plugin_diagnostic_json(track_id, &plugin.path);
        let parsed = serde_json::from_str::<serde_json::Value>(&result)
            .unwrap_or_else(|_| serde_json::json!({"ok":false,"code":"invalid_native_result"}));
        if parsed.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
            // Probe at insert: capture the output-bus manifest for
            // this binary so hydration stamps it onto the instance
            // from the first save. Best-effort — a failed probe
            // leaves the manifest unknown, never guessed.
            let _ = self.probe_and_register_plugin_output_buses(&plugin.path);
        }
        serde_json::json!({"plugin":plugin,"result":parsed}).to_string()
    }

    pub fn openutau_status_json(&self) -> String {
        serde_json::to_string(&crate::openutau::status())
            .unwrap_or_else(|_| "{\"installed\":false}".into())
    }

    /// Return the bounded structured note model used by the in-DAW vocal
    /// editor. Unlike note_preview(), this keeps timing, pitch, and lyric
    /// fields machine-readable for CLI/LLM tooling and piano-roll editing.
    pub fn openutau_notes_json(&self, source_path: &str) -> String {
        if let Err(error) = crate::openutau::validate_source_file(source_path) {
            return serde_json::json!({"ok": false, "code": "openutau_source_rejected", "error": error}).to_string();
        }
        let notes = crate::openutau::parse_notes(source_path);
        serde_json::json!({
            "ok": true,
            "source_path": source_path,
            "note_count": notes.len(),
            "notes": notes,
        })
        .to_string()
    }

    pub fn openutau_midi_notes_json(
        &self,
        source_path: &str,
        track_id: u32,
        sample_rate: u32,
        ticks_per_beat: u32,
    ) -> String {
        match crate::openutau::notes_as_midi(source_path, track_id, sample_rate, ticks_per_beat) {
            Ok(notes) => serde_json::json!({
                "ok": true,
                "operation": "openutau_midi_notes",
                "source_path": source_path,
                "track_id": track_id,
                "sample_rate": sample_rate,
                "ticks_per_beat": ticks_per_beat,
                "notes": notes,
            })
            .to_string(),
            Err(error) => serde_json::json!({
                "ok": false,
                "code": "openutau_midi_conversion_failed",
                "error": error,
            })
            .to_string(),
        }
    }

    pub fn openutau_midi_notes_at_bpm_json(
        &self,
        source_path: &str,
        track_id: u32,
        sample_rate: u32,
        ticks_per_beat: u32,
        _bpm: f64,
    ) -> String {
        self.openutau_midi_notes_json(source_path, track_id, sample_rate, ticks_per_beat)
    }

    /// Validate an OpenUtau source/render pair before it becomes a project
    /// vocal region. The actual render is intentionally external to the
    /// realtime engine; once rendered, the pair is fully reproducible from
    /// project metadata and the referenced audio asset.
    pub fn openutau_import_diagnostic_json(
        &self,
        source_path: &str,
        rendered_audio_path: &str,
    ) -> String {
        let import = crate::openutau::audit_import_files(source_path, rendered_audio_path);
        if let Ok(audit) = import {
            return serde_json::json!({
                "ok": true,
                "source_path": source_path,
                "rendered_audio_path": rendered_audio_path,
                "source_hash": audit.source_hash,
                "rendered_audio_hash": audit.rendered_audio_hash,
                "rendered_audio_bytes": audit.rendered_audio_bytes,
                "rendered_sample_rate": audit.rendered_sample_rate,
                "rendered_channels": audit.rendered_channels,
                "rendered_frames": audit.rendered_frames,
                "source_note_count": audit.source_note_count,
                "source_singers": audit.source_singers,
                "openutau": crate::openutau::status(),
            })
            .to_string();
        }
        serde_json::json!({
            "ok": false,
            "code": "openutau_import_rejected",
            "error": import.err(),
        })
        .to_string()
    }

    pub fn register_openutau_vocal(
        &self,
        source_path: &str,
        rendered_audio_path: &str,
    ) -> anyhow::Result<()> {
        let audit = crate::openutau::audit_import_files(source_path, rendered_audio_path)
            .map_err(anyhow::Error::msg)?;
        let mut vocals = self
            .openutau_vocals
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenUtau metadata lock poisoned"))?;
        if !vocals.iter().any(|entry| {
            entry.source_path == source_path && entry.rendered_audio_path == rendered_audio_path
        }) {
            vocals.push(OpenUtauVocalContract {
                source_path: source_path.to_owned(),
                rendered_audio_path: rendered_audio_path.to_owned(),
                singer: String::new(),
                source_generation: self.project_generation(),
                source_hash: audit.source_hash,
                rendered_audio_hash: audit.rendered_audio_hash,
                rendered_audio_bytes: audit.rendered_audio_bytes,
                rendered_sample_rate: audit.rendered_sample_rate,
                rendered_channels: audit.rendered_channels,
                rendered_frames: audit.rendered_frames,
                source_note_count: audit.source_note_count,
                source_singers: audit.source_singers,
                tuning: OpenUtauTuningContract {
                    scoop: 0.35,
                    vibrato: 0.45,
                    dynamics: 0.60,
                    consonants: 0.50,
                },
            });
        }
        Ok(())
    }

    pub fn set_openutau_tuning(
        &self,
        source_path: &str,
        rendered_audio_path: &str,
        scoop: f32,
        vibrato: f32,
        dynamics: f32,
        consonants: f32,
    ) -> anyhow::Result<()> {
        let values = [scoop, vibrato, dynamics, consonants];
        if values
            .iter()
            .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
        {
            return Err(anyhow::anyhow!(
                "OpenUtau tuning values must be normalized 0..=1"
            ));
        }
        let mut vocals = self
            .openutau_vocals
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenUtau metadata lock poisoned"))?;
        let Some(vocal) = vocals.iter_mut().find(|entry| {
            entry.source_path == source_path && entry.rendered_audio_path == rendered_audio_path
        }) else {
            return Err(anyhow::anyhow!("OpenUtau vocal source is not registered"));
        };
        vocal.tuning = OpenUtauTuningContract {
            scoop,
            vibrato,
            dynamics,
            consonants,
        };
        Ok(())
    }

    pub fn unregister_openutau_vocal(
        &self,
        source_path: &str,
        rendered_audio_path: &str,
    ) -> anyhow::Result<()> {
        let mut vocals = self
            .openutau_vocals
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenUtau metadata lock poisoned"))?;
        vocals.retain(|entry| {
            !(entry.source_path == source_path && entry.rendered_audio_path == rendered_audio_path)
        });
        Ok(())
    }
}

#[cfg(test)]
mod registry_snapshot_diagnostic_tests {
    #[test]
    fn registry_snapshot_json_reports_the_blocklist_shape() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let value: serde_json::Value =
            serde_json::from_str(&core.registry_snapshot_json()).expect("snapshot parses");
        assert_eq!(value.get("ok").and_then(serde_json::Value::as_bool), Some(true));
        assert_eq!(
            value.get("operation").and_then(serde_json::Value::as_str),
            Some("plugin_registry_snapshot")
        );
        for key in [
            "registered_count",
            "plugins",
            "blacklisted_ids",
            "failed_scans",
            "blocklist",
            "quarantined_hashes",
        ] {
            assert!(value.get(key).is_some(), "snapshot must carry {key}: {value}");
        }
        assert!(value["blacklisted_ids"].is_array());
        assert!(value["blocklist"].is_array());
        assert!(value["quarantined_hashes"].is_array());
    }

    #[test]
    fn probe_output_bus_manifest_parses_and_rejects_malformed_entries() {
        let probe = r#"{"parameters":[],"output_buses":[
            {"index":0,"name":"Main","channels":2,"layout":"stereo","speaker_arrangement":3,"bus_type":"main","flags":1},
            {"index":1,"name":"Surround","channels":2,"layout":"stereo","speaker_arrangement":3,"bus_type":"aux","flags":0},
            "junk",
            {"name":"NoIndex","channels":1,"layout":"mono","speaker_arrangement":4,"bus_type":"aux","flags":2}
        ]}"#;
        let buses = crate::parse_plugin_output_buses(probe);
        assert_eq!(buses.len(), 3, "non-object entry is skipped, rest parse");
        assert_eq!(buses[0].index, 0);
        assert_eq!(buses[0].name, "Main");
        assert_eq!(buses[0].layout, "stereo");
        assert_eq!(buses[0].speaker_arrangement, 3);
        assert_eq!(buses[0].bus_type, "main");
        assert_eq!(buses[1].bus_type, "aux");
        assert_eq!(buses[2].index, 3, "missing index falls back to array position");
        assert_eq!(buses[2].channels, 1);
        // Absent/empty/malformed probes report unknown, never buses.
        assert!(crate::parse_plugin_output_buses(r#"{"parameters":[]}"#).is_empty());
        assert!(crate::parse_plugin_output_buses(r#"{"output_buses":[]}"#).is_empty());
        assert!(crate::parse_plugin_output_buses("not json").is_empty());
        assert!(crate::parse_plugin_output_buses("").is_empty());
    }

    #[test]
    fn output_bus_diagnostic_without_sandbox_slot_reports_unavailable() {
        let core = crate::HirariCore::new().expect("core must initialize");
        for response in [
            core.plugin_output_buses_diagnostic_json(1, 0),
            core.plugin_output_buses_reprobe_diagnostic_json(1, 0),
        ] {
            let value: serde_json::Value =
                serde_json::from_str(&response).expect("diagnostic parses");
            assert_eq!(value.get("ok").and_then(serde_json::Value::as_bool), Some(false));
            assert_eq!(
                value.get("code").and_then(serde_json::Value::as_str),
                Some("sandbox_slot_unavailable")
            );
            assert_eq!(
                value.get("output_buses").and_then(serde_json::Value::as_array).map(Vec::len),
                Some(0)
            );
            assert_eq!(
                value.get("routing").and_then(serde_json::Value::as_str),
                Some("not_yet_routed"),
                "manifest wave must not claim routing: {response}"
            );
        }
    }

    #[test]
    fn clear_quarantine_hash_diagnostic_rejects_junk_and_absent_hashes() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let junk =
            serde_json::from_str::<serde_json::Value>(&core.clear_quarantine_hash_diagnostic_json("nope"))
                .expect("diagnostic parses");
        assert_eq!(junk.get("ok").and_then(serde_json::Value::as_bool), Some(false));

        // A well-formed hash that was never quarantined clears
        // nothing and still succeeds (no store write happens).
        let absent = format!("{}0", "a".repeat(63));
        let absent_response: serde_json::Value = serde_json::from_str(
            &core.clear_quarantine_hash_diagnostic_json(&absent),
        )
        .expect("diagnostic parses");
        assert_eq!(
            absent_response.get("ok").and_then(serde_json::Value::as_bool),
            Some(true)
        );
        assert_eq!(
            absent_response
                .get("cleared")
                .and_then(serde_json::Value::as_bool),
            Some(false)
        );
    }
}
