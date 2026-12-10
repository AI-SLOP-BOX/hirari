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

/// Parses the descriptor `vendor`/`version` identity out of one
/// worker `--params` probe document (the probe consumer for the
/// fields `apply_probe_metadata` copies into catalog records).
/// Absent, non-string, blank, over-long, or control-carrying values
/// report unreported — never a guess — mirroring the catalog's
/// rules, with the contract registry's cleaning as the final gate.
pub(crate) fn parse_plugin_probe_identity(
    probe_json: &str,
) -> crate::project_contracts::PluginProbeIdentity {
    let text = |document: &serde_json::Value, key: &str| -> Option<String> {
        document
            .get(key)
            .and_then(serde_json::Value::as_str)
            .and_then(crate::project_contracts::clean_plugin_probe_identity_text)
    };
    let Ok(document) = serde_json::from_str::<serde_json::Value>(probe_json) else {
        return crate::project_contracts::PluginProbeIdentity::default();
    };
    crate::project_contracts::PluginProbeIdentity {
        vendor: text(&document, "vendor"),
        version: text(&document, "version").unwrap_or_default(),
        // The probe document carries no hash of its own binary; the
        // registration site binds the catalog-computed hash instead.
        binary_hash: None,
    }
}

/// One planned aux binding from [`plan_aux_output_bindings`]:
/// manifest bus `bus_index` (1..=4) lands on a new aux track named
/// `name`, or on `existing_destination` when a live binding for that
/// bus still points at a track that exists (the idempotent re-run).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AuxOutputPlan {
    pub bus_index: u32,
    pub name: String,
    pub existing_destination: Option<u32>,
}

/// Sanitizes a plug-in label for aux track names: control characters
/// stripped, trimmed, capped at 48 chars, never empty (snapshot
/// display name, else bundle file stem, else `Plugin`).
fn aux_output_plugin_label(display_name: &str, path: &str) -> String {
    let clean = |text: &str| -> String {
        text.chars()
            .filter(|character| !character.is_control())
            .collect::<String>()
            .trim()
            .chars()
            .take(48)
            .collect()
    };
    let named = clean(display_name);
    if !named.is_empty() {
        return named;
    }
    let stem = std::path::Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stemmed = clean(&stem);
    if !stemmed.is_empty() {
        return stemmed;
    }
    "Plugin".to_owned()
}

/// Plans ENABLE OUTPUTS over one probed manifest. Only exactly-stereo
/// aux buses within the staged plane cap (`1..=4`) are usable this
/// wave — non-stereo buses stage silence by design (protocol v15),
/// and buses past the cap have no plane. Refusals are named codes,
/// never guesses: an empty manifest is `output_buses_unknown` (the
/// probe answered nothing), a manifest with no usable aux bus is
/// `plugin_no_aux_outputs`.
pub(crate) fn plan_aux_output_bindings(
    manifest: &[crate::project_contracts::PluginOutputBusContract],
    existing: &[crate::project_contracts::AuxOutputBinding],
    plugin_label: &str,
    dest_exists: &dyn Fn(u32) -> bool,
) -> Result<Vec<AuxOutputPlan>, &'static str> {
    use crate::project_contracts::MAX_AUX_ROUTE_BUS_INDEX;
    if manifest.is_empty() {
        return Err("output_buses_unknown");
    }
    let mut plans: Vec<AuxOutputPlan> = Vec::new();
    for bus in manifest {
        if bus.index == 0
            || bus.index > MAX_AUX_ROUTE_BUS_INDEX
            || bus.channels != 2
            || plans.iter().any(|plan| plan.bus_index == bus.index)
        {
            continue;
        }
        let existing_destination = existing
            .iter()
            .find(|binding| {
                binding.source_bus_index == bus.index
                    && dest_exists(binding.destination_track_id)
            })
            .map(|binding| binding.destination_track_id);
        plans.push(AuxOutputPlan {
            bus_index: bus.index,
            name: format!("{plugin_label} Out {}", bus.index + 1),
            existing_destination,
        });
    }
    if plans.is_empty() {
        return Err("plugin_no_aux_outputs");
    }
    Ok(plans)
}

/// Restores one engine's aux-binding registry to `snapshot` (the set
/// captured before an ENABLE OUTPUTS attempt): clears any bindings
/// the attempt registered and re-registers the snapshot. ENABLE
/// failure cleanup uses it so bindings registered by earlier plans in
/// the same call cannot survive pointing at aux tracks the failure
/// path just removed, while bindings that existed before the call
/// survive verbatim. Returns false when a snapshot binding is
/// refused (they were live before the call, so this is a registry
/// invariant breach, not a user error).
pub(crate) fn restore_aux_output_bindings_for_engine(
    engine_key: usize,
    snapshot: &[crate::project_contracts::AuxOutputBinding],
) -> bool {
    if engine_key == 0 {
        return snapshot.is_empty();
    }
    crate::project_contracts::clear_aux_output_bindings_for_engine(engine_key);
    for binding in snapshot {
        if !crate::project_contracts::register_aux_output_binding(*binding) {
            return false;
        }
    }
    true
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
    /// orphans with no catalog row), extended with the fingerprint
    /// scan-cache blacklist (`blacklist_entries`: one
    /// `{path, reason, fingerprint}` object per record verbatim as
    /// stored, `fingerprint` null on legacy lines). The registry
    /// snapshot lives in the catalog module, which this wrapper
    /// leaves untouched; the scan-cache listing is merged here.
    /// Cheap in-memory reads only; never rescans plugin folders.
    pub fn registry_snapshot_json(&self) -> String {
        let mut snapshot = crate::plugin_catalog::registry_snapshot_value();
        let blacklist_entries: Vec<serde_json::Value> =
            crate::plugin_blacklist::list_entries()
                .iter()
                .map(|entry| {
                    serde_json::json!({
                        "path": entry.path,
                        "reason": entry.reason,
                        "fingerprint": entry.fingerprint,
                    })
                })
                .collect();
        if let serde_json::Value::Object(map) = &mut snapshot {
            map.insert(
                "blacklist_entries".to_owned(),
                serde_json::Value::Array(blacklist_entries),
            );
        }
        snapshot.to_string()
    }

    /// Clear every fingerprint scan-cache blacklist record carrying
    /// `fingerprint` (decimal, as stored in the blacklist file).
    /// This is the only clear that reaches records whose binary is
    /// gone — the path-based clear recomputes a binary identity and
    /// refuses before it can touch the scan-cache store. Records
    /// stored without a fingerprint cannot be reached by this
    /// diagnostic; those clear by path through
    /// `clear_blocklist_entry_diagnostic_json`.
    pub fn clear_blacklist_fingerprint_diagnostic_json(&self, fingerprint: &str) -> String {
        match fingerprint.trim().parse::<u64>() {
            Ok(fingerprint) => {
                match crate::plugin_blacklist::clear_by_fingerprint(fingerprint) {
                    Ok(removed_count) => serde_json::json!({
                        "ok": true,
                        "operation": "clear_blacklist_fingerprint",
                        "fingerprint": fingerprint,
                        "cleared": removed_count > 0,
                        "removed_count": removed_count,
                    })
                    .to_string(),
                    Err(error) => serde_json::json!({
                        "ok": false,
                        "code": "plugin_blacklist_clear_failed",
                        "fingerprint": fingerprint,
                        "message": error.to_string(),
                    })
                    .to_string(),
                }
            }
            Err(_) => serde_json::json!({
                "ok": false,
                "code": "plugin_blacklist_clear_failed",
                "fingerprint": fingerprint,
                "message": "invalid fingerprint",
            })
            .to_string(),
        }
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
            Ok(plugin) => {
                // This diagnostic already paid for the probe; register
                // the reported identity so the next save stamps it
                // onto the instance (see `stamp_plugin_probe_identities`).
                crate::project_contracts::register_plugin_probe_identity_with_hash(
                    path,
                    Some(plugin.vendor.as_str()),
                    &plugin.version,
                    Some(plugin.binary_hash.as_str()),
                );
                serde_json::json!({
                    "ok": true,
                    "operation": "plugin_probe_metadata",
                    "plugin": plugin,
                })
                .to_string()
            }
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
    /// output-bus manifest and descriptor vendor/version identity,
    /// and registers both for hydration. Returns the manifest
    /// (empty when the probe is unavailable or the format reports
    /// no buses — `[]` is the probe's unknown answer, never a
    /// fabricated bus list). The identity registration merges: a
    /// probe that omits vendor/version leaves any previously
    /// reported identity intact.
    fn probe_and_register_plugin_metadata(
        &self,
        path: &str,
    ) -> Vec<crate::project_contracts::PluginOutputBusContract> {
        let probe = crate::plugin_catalog::probe_worker_parameters(path);
        let buses = probe
            .as_deref()
            .map(parse_plugin_output_buses)
            .unwrap_or_default();
        let identity = probe
            .as_deref()
            .map(parse_plugin_probe_identity)
            .unwrap_or_default();
        crate::project_contracts::register_plugin_output_buses(path, buses.clone());
        // The probe JSON carries no hash of its own binary, so bind
        // the identity to the catalog-computed content hash of the
        // probed path. This is a probe path (insert / first
        // display), the one place the hash read is already paid for
        // in spirit; a missing binary yields `None` (hash-less
        // entry, legacy merge behavior).
        let binary_hash = crate::plugin_catalog::binary_hash_for_path(path);
        crate::project_contracts::register_plugin_probe_identity_with_hash(
            path,
            identity.vendor.as_deref(),
            &identity.version,
            binary_hash.as_deref(),
        );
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
                (self.probe_and_register_plugin_metadata(&path), "probe")
            }
        } else {
            (self.probe_and_register_plugin_metadata(&path), "probe")
        };
        let bindings = self.aux_output_bindings_readback(track_id, plugin_index);
        let routing = if bindings.is_empty() {
            "not_yet_routed"
        } else {
            "aux_routed"
        };
        serde_json::json!({
            "ok": true,
            "source": source,
            "track_id": track_id,
            "plugin_index": plugin_index,
            "path": path,
            "output_buses": buses,
            "routing": routing,
            "aux_bindings": bindings
                .iter()
                .map(|binding| {
                    serde_json::json!({
                        "bus_index": binding.source_bus_index,
                        "destination_id": binding.destination_track_id,
                        "gain": binding.gain,
                    })
                })
                .collect::<Vec<_>>(),
        })
        .to_string()
    }

    /// Live aux bindings for one sandbox slot on this core's engine
    /// (empty when no engine is bound or none were ENABLEd).
    fn aux_output_bindings_readback(
        &self,
        track_id: u32,
        plugin_index: u32,
    ) -> Vec<crate::project_contracts::AuxOutputBinding> {
        let Some(engine_key) = self.engine_opt().map(|engine| engine.engine_block_state()) else {
            return Vec::new();
        };
        if engine_key == 0 {
            return Vec::new();
        }
        crate::project_contracts::aux_output_bindings_for_engine(engine_key)
            .into_iter()
            .filter(|binding| {
                binding.source_track_id == track_id && binding.plugin_index == plugin_index
            })
            .collect()
    }

    /// Output-bus manifest for one sandbox slot: the registered
    /// probe manifest for its binary, probing once on first read.
    /// `routing` reports the live binding readback: `aux_routed`
    /// with `aux_bindings` once ENABLE OUTPUTS bound this slot,
    /// otherwise `not_yet_routed`.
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

    /// ENABLE OUTPUTS (round-16 P1-1 remainder): creates one aux
    /// track per usable manifest bus (`"{plugin} Out {index+1}"`)
    /// and binds plug-in bus → aux track at unity gain in the live
    /// binding registry the graph walk's aux tap reads. No kernel
    /// route is created: kernel fanout carries only the source's
    /// main pair, so a kernel edge would sum the wrong signal into
    /// the aux track (see the `source_bus_index` contract doc). The
    /// manifest is re-probed only when no registered manifest exists
    /// (there is no staleness metadata to judge a cached one by; the
    /// strip's RE-PROBE forces freshness explicitly). Refusals name
    /// their code and create nothing: `sandbox_slot_unavailable`,
    /// `output_buses_unknown`, `plugin_no_aux_outputs`,
    /// `engine_unavailable`, `aux_track_creation_failed`. A second
    /// run over the same slot is an idempotent no-op success that
    /// reports the existing bindings.
    pub fn plugin_enable_outputs_diagnostic_json(
        &self,
        track_id: u32,
        plugin_index: u32,
    ) -> String {
        let refusal = |code: &str,
                       path: Option<String>,
                       buses: Vec<crate::project_contracts::PluginOutputBusContract>|
         -> String {
            let bindings = self.aux_output_bindings_readback(track_id, plugin_index);
            serde_json::json!({
                "ok": false,
                "code": code,
                "operation": "enable_plugin_outputs",
                "track_id": track_id,
                "plugin_index": plugin_index,
                "path": path,
                "output_buses": buses,
                "routing": if bindings.is_empty() { "not_yet_routed" } else { "aux_routed" },
                "aux_bindings": bindings
                    .iter()
                    .map(|binding| serde_json::json!({
                        "bus_index": binding.source_bus_index,
                        "destination_id": binding.destination_track_id,
                        "gain": binding.gain,
                    }))
                    .collect::<Vec<_>>(),
                "created": [],
            })
            .to_string()
        };
        let Some(path) = self.sandbox_slot_path(track_id, plugin_index) else {
            return refusal("sandbox_slot_unavailable", None, Vec::new());
        };
        let mut manifest = crate::project_contracts::plugin_output_buses_for_path(&path);
        if manifest.is_empty() {
            manifest = self.probe_and_register_plugin_metadata(&path);
        }
        if manifest.is_empty() {
            return refusal("output_buses_unknown", Some(path), manifest);
        }
        let Some(engine) = self.engine_opt() else {
            return refusal("engine_unavailable", Some(path), manifest);
        };
        let engine_key = engine.engine_block_state();
        if engine_key == 0 {
            return refusal("engine_unavailable", Some(path), manifest);
        }
        let existing: Vec<crate::project_contracts::AuxOutputBinding> =
            crate::project_contracts::aux_output_bindings_for_engine(engine_key)
                .into_iter()
                .filter(|binding| {
                    binding.source_track_id == track_id
                        && binding.plugin_index == plugin_index
                })
                .collect();
        let display_name = self
            .sandbox_snapshots()
            .into_iter()
            .find(|snapshot| {
                snapshot.track_id == track_id && snapshot.plugin_index == plugin_index
            })
            .map(|snapshot| snapshot.display_name)
            .unwrap_or_default();
        let label = aux_output_plugin_label(&display_name, &path);
        // Binding destinations survive only while their track exists
        // in the live layout (a removed aux track replans as a fresh
        // creation instead of resurrecting a dead id).
        let layout_track_ids: std::collections::HashSet<u32> =
            serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
                .ok()
                .and_then(|layout| layout.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|track| track.get("id").and_then(serde_json::Value::as_u64))
                .filter_map(|id| u32::try_from(id).ok())
                .collect();
        let plans = match plan_aux_output_bindings(
            &manifest,
            &existing,
            &label,
            &move |dest: u32| layout_track_ids.contains(&dest),
        ) {
            Ok(plans) => plans,
            Err(code) => return refusal(code, Some(path), manifest),
        };
        // Snapshot the engine's whole registry before mutating it so a
        // failure below can roll back bindings registered by earlier
        // plans in this call (their aux tracks are removed too) while
        // pre-existing bindings survive verbatim.
        let pre_enable_bindings =
            crate::project_contracts::aux_output_bindings_for_engine(engine_key);
        let mut created = Vec::new();
        let mut created_ids: Vec<u32> = Vec::new();
        let mut bound = Vec::new();
        for plan in &plans {
            let destination_id = if let Some(id) = plan.existing_destination {
                id
            } else {
                let id = self.add_aux_track();
                if id == 0 {
                    for created_id in &created_ids {
                        let _ = self.remove_track(*created_id);
                    }
                    let _ =
                        restore_aux_output_bindings_for_engine(engine_key, &pre_enable_bindings);
                    return refusal("aux_track_creation_failed", Some(path), manifest);
                }
                created_ids.push(id);
                let _ = self.set_track_name(id, &plan.name);
                created.push(serde_json::json!({
                    "bus_index": plan.bus_index,
                    "track_id": id,
                    "name": plan.name,
                }));
                id
            };
            let binding = crate::project_contracts::AuxOutputBinding {
                engine_key,
                source_track_id: track_id,
                plugin_index,
                source_bus_index: plan.bus_index,
                destination_track_id: destination_id,
                gain: 1.0,
            };
            if !crate::project_contracts::register_aux_output_binding(binding) {
                for created_id in &created_ids {
                    let _ = self.remove_track(*created_id);
                }
                let _ = restore_aux_output_bindings_for_engine(engine_key, &pre_enable_bindings);
                return refusal("aux_binding_rejected", Some(path), manifest);
            }
            crate::plugin_sandbox_host::chain::preallocate_staged_aux_planes(
                track_id,
                plugin_index,
            );
            bound.push(serde_json::json!({
                "bus_index": plan.bus_index,
                "destination_id": destination_id,
                "gain": 1.0,
            }));
        }
        serde_json::json!({
            "ok": true,
            "operation": "enable_plugin_outputs",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "path": path,
            "created": created,
            "bindings": bound,
            "output_buses": manifest,
            "routing": "aux_routed",
        })
        .to_string()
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
            let _ = self.probe_and_register_plugin_metadata(&plugin.path);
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
            "blacklist_entries",
        ] {
            assert!(value.get(key).is_some(), "snapshot must carry {key}: {value}");
        }
        assert!(value["blacklisted_ids"].is_array());
        assert!(value["blocklist"].is_array());
        assert!(value["quarantined_hashes"].is_array());
        assert!(value["blacklist_entries"].is_array());
    }

    #[test]
    fn blacklist_entries_list_in_snapshot_and_clear_by_fingerprint_removes_them() {
        let core = crate::HirariCore::new().expect("core must initialize");
        // Seed the process-wide scan-cache blacklist through its
        // record-failure export (the store's own admission path) with
        // a uniquely-named fake binary, so the fingerprint — a hash
        // of path + contents — cannot collide with any other entry
        // the shared store may hold on this machine.
        let directory = std::env::temp_dir().join(format!(
            "hirari-blacklist-snapshot-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory");
        let plugin = directory.join("ScanCacheFake.clap");
        std::fs::write(&plugin, b"hirari fake scan-cache blacklist entry\n")
            .expect("fake plugin must write");
        let canonical = std::fs::canonicalize(&plugin).expect("fake plugin must canonicalize");
        let path_text = canonical.to_string_lossy().into_owned();
        let fingerprint = crate::plugin_fingerprint::fingerprint_path(&canonical)
            .expect("fake plugin must fingerprint");
        assert!(
            unsafe {
                crate::plugin_blacklist::hirari_plugin_scan_cache_record_failure(
                    path_text.as_ptr(),
                    path_text.len(),
                    17,
                )
            },
            "seeding the scan-cache blacklist must persist"
        );

        let seeded: serde_json::Value =
            serde_json::from_str(&core.registry_snapshot_json()).expect("snapshot parses");
        let entries = seeded["blacklist_entries"]
            .as_array()
            .expect("blacklist_entries array");
        let entry = entries
            .iter()
            .find(|entry| {
                entry.get("fingerprint").and_then(serde_json::Value::as_u64)
                    == Some(fingerprint)
            })
            .unwrap_or_else(|| panic!("seeded entry must list: {seeded}"));
        assert_eq!(
            entry.get("path").and_then(serde_json::Value::as_str),
            Some(path_text.as_str()),
            "the stored path lists verbatim: {entry}"
        );
        assert_eq!(
            entry.get("reason").and_then(serde_json::Value::as_u64),
            Some(17),
            "the stored numeric reason lists verbatim: {entry}"
        );

        let cleared: serde_json::Value = serde_json::from_str(
            &core.clear_blacklist_fingerprint_diagnostic_json(&fingerprint.to_string()),
        )
        .expect("diagnostic parses");
        assert_eq!(cleared.get("ok").and_then(serde_json::Value::as_bool), Some(true));
        assert_eq!(
            cleared.get("cleared").and_then(serde_json::Value::as_bool),
            Some(true)
        );
        assert_eq!(
            cleared
                .get("removed_count")
                .and_then(serde_json::Value::as_u64),
            Some(1)
        );

        let after: serde_json::Value =
            serde_json::from_str(&core.registry_snapshot_json()).expect("snapshot parses");
        let after_entries = after["blacklist_entries"]
            .as_array()
            .expect("blacklist_entries array");
        assert!(
            !after_entries.iter().any(|entry| {
                entry.get("fingerprint").and_then(serde_json::Value::as_u64)
                    == Some(fingerprint)
            }),
            "the cleared entry must leave the snapshot: {after}"
        );

        // Clearing again is a no-op success.
        let again: serde_json::Value = serde_json::from_str(
            &core.clear_blacklist_fingerprint_diagnostic_json(&fingerprint.to_string()),
        )
        .expect("diagnostic parses");
        assert_eq!(again.get("ok").and_then(serde_json::Value::as_bool), Some(true));
        assert_eq!(
            again.get("cleared").and_then(serde_json::Value::as_bool),
            Some(false)
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn clear_blacklist_fingerprint_diagnostic_rejects_junk() {
        let core = crate::HirariCore::new().expect("core must initialize");
        for junk in ["", "nope", "-1", "1.5", "99999999999999999999999"] {
            let response: serde_json::Value = serde_json::from_str(
                &core.clear_blacklist_fingerprint_diagnostic_json(junk),
            )
            .expect("diagnostic parses");
            assert_eq!(
                response.get("ok").and_then(serde_json::Value::as_bool),
                Some(false),
                "junk fingerprint {junk:?} must refuse: {response}"
            );
            assert_eq!(
                response.get("code").and_then(serde_json::Value::as_str),
                Some("plugin_blacklist_clear_failed")
            );
        }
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
    fn probe_identity_parses_vendor_version_and_never_guesses() {
        let identity =
            crate::parse_plugin_probe_identity(r#"{"vendor":"Acme Audio","version":"2.4.1"}"#);
        assert_eq!(identity.vendor.as_deref(), Some("Acme Audio"));
        assert_eq!(identity.version, "2.4.1");
        // Absent/empty/malformed/sentinel probes report unreported.
        for probe in [
            r#"{"parameters":[]}"#,
            r#"{"vendor":"","version":""}"#,
            r#"{"vendor":"unknown","version":"unknown"}"#,
            r#"{"vendor":7,"version":null}"#,
            "not json",
            "",
        ] {
            let identity = crate::parse_plugin_probe_identity(probe);
            assert_eq!(identity.vendor, None, "probe {probe:?} must not report a vendor");
            assert_eq!(identity.version, "", "probe {probe:?} must not report a version");
        }
        // Control-carrying and over-long values are dropped, not kept.
        let control = crate::parse_plugin_probe_identity("{\"vendor\":\"Acme\\nAudio\"}");
        assert_eq!(control.vendor, None);
        let overlong =
            crate::parse_plugin_probe_identity(&format!(r#"{{"vendor":"{}"}}"#, "x".repeat(257)));
        assert_eq!(overlong.vendor, None);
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

    fn bus(index: u32, channels: u32) -> crate::project_contracts::PluginOutputBusContract {
        crate::project_contracts::PluginOutputBusContract {
            index,
            name: String::new(),
            channels,
            layout: if channels == 2 {
                "stereo".to_owned()
            } else {
                "custom".to_owned()
            },
            speaker_arrangement: 3,
            bus_type: if index == 0 {
                "main".to_owned()
            } else {
                "aux".to_owned()
            },
            flags: 0,
        }
    }

    #[test]
    fn enable_outputs_planner_selects_stereo_aux_buses_within_the_plane_cap() {
        let manifest = vec![
            bus(0, 2),
            bus(1, 2),
            bus(2, 6),
            bus(3, 2),
            bus(4, 2),
            bus(5, 2),
            bus(1, 2),
        ];
        let plans = crate::plan_aux_output_bindings(&manifest, &[], "Keys", &|_| false)
            .expect("stereo aux buses plan");
        let planned: Vec<(u32, &str)> = plans
            .iter()
            .map(|plan| (plan.bus_index, plan.name.as_str()))
            .collect();
        assert_eq!(
            planned,
            vec![
                (1, "Keys Out 2"),
                (3, "Keys Out 4"),
                (4, "Keys Out 5"),
            ],
            "mono/multichannel, past-cap, and duplicate buses never plan: {plans:?}"
        );
        assert!(plans.iter().all(|plan| plan.existing_destination.is_none()));
    }

    #[test]
    fn enable_outputs_planner_refuses_unknown_and_auxless_manifests() {
        assert_eq!(
            crate::plan_aux_output_bindings(&[], &[], "Keys", &|_| true),
            Err("output_buses_unknown"),
            "an empty probe answer is unknown, never guessed"
        );
        assert_eq!(
            crate::plan_aux_output_bindings(&[bus(0, 2)], &[], "Keys", &|_| true),
            Err("plugin_no_aux_outputs"),
            "a main-only plug-in has nothing to enable"
        );
        assert_eq!(
            crate::plan_aux_output_bindings(&[bus(0, 2), bus(1, 1)], &[], "Keys", &|_| true),
            Err("plugin_no_aux_outputs"),
            "a mono aux bus stages silence this wave and does not plan"
        );
    }

    #[test]
    fn enable_outputs_planner_reuses_live_bindings_and_replans_dead_ones() {
        let manifest = vec![bus(0, 2), bus(1, 2), bus(2, 2)];
        let existing = vec![
            crate::project_contracts::AuxOutputBinding {
                engine_key: 1,
                source_track_id: 7,
                plugin_index: 0,
                source_bus_index: 1,
                destination_track_id: 21,
                gain: 1.0,
            },
            crate::project_contracts::AuxOutputBinding {
                engine_key: 1,
                source_track_id: 7,
                plugin_index: 0,
                source_bus_index: 2,
                destination_track_id: 22,
                gain: 1.0,
            },
        ];
        // Track 22 was removed: its bus replans as a creation while
        // the live binding is reused (second ENABLE run = no-op).
        let plans = crate::plan_aux_output_bindings(
            &manifest,
            &existing,
            "Keys",
            &|dest: u32| dest == 21,
        )
        .expect("plans");
        assert_eq!(plans[0].existing_destination, Some(21));
        assert_eq!(plans[1].existing_destination, None);
        assert_eq!(plans[1].name, "Keys Out 3");
    }

    #[test]
    fn enable_outputs_without_a_sandbox_slot_refuses_by_name() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let value: serde_json::Value =
            serde_json::from_str(&core.plugin_enable_outputs_diagnostic_json(1, 0))
                .expect("diagnostic parses");
        assert_eq!(value.get("ok").and_then(serde_json::Value::as_bool), Some(false));
        assert_eq!(
            value.get("code").and_then(serde_json::Value::as_str),
            Some("sandbox_slot_unavailable")
        );
        assert_eq!(
            value.get("routing").and_then(serde_json::Value::as_str),
            Some("not_yet_routed"),
            "a refusal must not claim routing: {value}"
        );
        assert_eq!(
            value
                .get("created")
                .and_then(serde_json::Value::as_array)
                .map(Vec::len),
            Some(0)
        );
    }

    // ENABLE failure cleanup seam: there is no fault-injection seam for
    // `add_aux_track`, so the cleanup helper ENABLE calls on both of
    // its failure paths is pinned directly — a binding registered by
    // plan 1 of a failed call must be gone afterwards, and bindings
    // that pre-existed the call must survive verbatim.
    #[test]
    fn enable_outputs_failure_cleanup_drops_bindings_registered_by_earlier_plans() {
        let engine_key = 0xa170_0000usize + (std::process::id() as usize % 10_000) * 16;
        crate::project_contracts::clear_aux_output_bindings_for_engine(engine_key);
        let pre_existing = crate::project_contracts::AuxOutputBinding {
            engine_key,
            source_track_id: 7,
            plugin_index: 0,
            source_bus_index: 1,
            destination_track_id: 21,
            gain: 1.0,
        };
        let plan_one = crate::project_contracts::AuxOutputBinding {
            engine_key,
            source_track_id: 7,
            plugin_index: 0,
            source_bus_index: 2,
            destination_track_id: 22,
            gain: 1.0,
        };

        // Fresh ENABLE whose plan 2 fails: plan 1's binding is gone.
        assert!(crate::project_contracts::register_aux_output_binding(plan_one));
        assert!(crate::restore_aux_output_bindings_for_engine(engine_key, &[]));
        assert!(
            crate::project_contracts::aux_output_bindings_for_engine(engine_key).is_empty(),
            "the failed call's plan-1 binding must not survive"
        );

        // ENABLE over a pre-existing binding whose later plan fails:
        // the new binding drops, the pre-existing one survives.
        assert!(crate::project_contracts::register_aux_output_binding(pre_existing));
        assert!(crate::project_contracts::register_aux_output_binding(plan_one));
        assert_eq!(
            crate::project_contracts::aux_output_bindings_for_engine(engine_key).len(),
            2
        );
        assert!(crate::restore_aux_output_bindings_for_engine(
            engine_key,
            &[pre_existing]
        ));
        assert_eq!(
            crate::project_contracts::aux_output_bindings_for_engine(engine_key),
            vec![pre_existing]
        );
        crate::project_contracts::clear_aux_output_bindings_for_engine(engine_key);
    }
}
