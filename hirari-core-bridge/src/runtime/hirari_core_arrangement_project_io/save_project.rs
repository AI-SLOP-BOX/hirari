

impl HirariCore {

    /// The canonical user-facing save: a typed JSON project document. Every
    /// Rust-owned session state (mixer snapshots, control room, track
    /// stacks, VCA groups) travels inside the document, so a save can never
    /// silently drop state the legacy native serializer does not know
    /// about. The legacy binary container remains a rollback and import
    /// format only (`save_project_legacy_native`).
    pub fn save_project(&self, path: &str) -> bool {
        self.save_project_with_recording_acknowledgement(path, true)
    }

    /// Autosaves can be rotated or overwritten on project switches. Keep
    /// their source recordings recoverable until an explicit project save.
    pub fn save_project_autosave(&self, path: &str) -> bool {
        self.save_project_with_recording_acknowledgement(path, false)
    }

    fn save_project_with_recording_acknowledgement(&self, path: &str, acknowledge: bool) -> bool {
        if path.trim().is_empty() {
            return false;
        }
        let Ok(_project_transaction) = self.project_transaction.lock() else {
            return false;
        };
        let save_generation = self.project_generation();
        let name = std::path::Path::new(path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .filter(|stem| !stem.trim().is_empty())
            .unwrap_or_else(|| "Untitled".to_owned());
        let bpm = self
            .engine_opt()
            .map(|engine| engine.get_tempo())
            .filter(|bpm| bpm.is_finite() && (20.0..=300.0).contains(bpm))
            .unwrap_or(120.0);
        let saved = self
            .build_project_document_v2_with_layout(&name, bpm, None)
            .and_then(|mut document| {
                Self::finalize_project_document_snapshot_v2(path, &mut document)?;
                document.save_atomic(path)?;
                if acknowledge {
                    self.acknowledge_saved_recordings(path, &document);
                }
                Ok(())
            })
            .map_err(|error| {
                log::error!("failed to save project to {path}: {error}");
            })
            .is_ok();
        saved
            && self.project_generation() == save_generation
            && std::fs::metadata(path)
                .map(|meta| meta.is_file() && meta.len() > 0)
                .unwrap_or(false)
    }

    /// The legacy binary container writer. Kept for the rollback checkpoint
    /// in the load path and as the reference format for older readers; the
    /// UI-facing save uses the canonical JSON document instead.
    pub fn save_project_legacy_native(&self, path: &str) -> bool {
        self.save_project_legacy_native_with_optional_ui_midi_notes(path, None)
    }

    fn save_project_legacy_native_with_optional_ui_midi_notes(
        &self,
        path: &str,
        ui_midi_notes_json: Option<&str>,
    ) -> bool {
        // The legacy pipeline keeps the backup-chain rotation and sidecar
        // verification; only the UI-facing save moved to the canonical
        // document.
        self.save_project_with_optional_ui_midi_notes(path, ui_midi_notes_json)
    }

    /// Saves the native project and the UI piano-roll overlay as one
    /// recoverable publication. The UI sidecar is part of the save boundary:
    /// a failed overlay write must not leave a new native project paired with
    /// stale piano-roll data from the previous save.
    pub fn save_project_with_ui_midi_notes(&self, path: &str, notes_json: &str) -> bool {
        if serde_json::from_str::<serde_json::Value>(notes_json).is_err() {
            return false;
        }
        self.save_project_with_optional_ui_midi_notes(path, Some(notes_json))
    }

    fn save_project_with_optional_ui_midi_notes(
        &self,
        path: &str,
        ui_midi_notes_json: Option<&str>,
    ) -> bool {
        let Ok(_project_transaction) = self.project_transaction.lock() else {
            return false;
        };
        if path.trim().is_empty() {
            return false;
        }
        // Native mutations use their own engine lock and may arrive while
        // sidecars are being serialized. Reject a stale publication instead
        // of letting an older snapshot overwrite a newer edit.
        let save_generation = self.project_generation();
        let had_primary = std::path::Path::new(path).is_file();
        let mut sidecars = vec![
            Self::comping_sidecar_path(path),
            Self::midi_sidecar_path(path),
        ];
        if ui_midi_notes_json.is_some() {
            sidecars.push(PathBuf::from(format!("{path}.midi.json")));
        }
        let mut sidecar_backups = Vec::with_capacity(sidecars.len());
        for sidecar in &sidecars {
            let backup = std::path::PathBuf::from(format!("{}.bak.1", sidecar.display()));
            let existed = sidecar.is_file();
            let sidecar_text = sidecar.to_string_lossy();
            if crate::persistence::PersistenceOrchestrator::new(10)
                .rotate_existing_backup_chain(&sidecar_text)
                .is_err()
            {
                return false;
            }
            sidecar_backups.push((backup, existed));
        }
        // The native serializer predates the Rust persistence layer. Preserve
        // the current primary before delegating to it so the regular Save
        // button gets the same recovery guarantee as save_project_v2.
        if crate::persistence::PersistenceOrchestrator::new(10)
            .rotate_existing_backup(path)
            .is_err()
        {
            return false;
        }
        if ui_midi_notes_json.is_some() {
            let midi_backup = PathBuf::from(format!("{path}.midi.json.bak.1"));
            let project_backup = PathBuf::from(format!("{path}.bak.1"));
            if midi_backup.is_file() {
                let project_identity = std::fs::read(&project_backup)
                    .ok()
                    .zip(std::fs::metadata(&project_backup).ok())
                    .and_then(|(bytes, metadata)| {
                        let modified_ns = metadata
                            .modified()
                            .ok()?
                            .duration_since(std::time::UNIX_EPOCH)
                            .ok()?
                            .as_nanos();
                        Some((
                            crate::persistence::PersistenceOrchestrator::calculate_checksum(&bytes),
                            modified_ns,
                        ))
                    });
                if let Some((checksum, modified_ns)) = project_identity {
                    if let Ok(notes_bytes) = std::fs::read(&midi_backup) {
                        if let Ok(notes_value) =
                            serde_json::from_slice::<serde_json::Value>(&notes_bytes)
                        {
                            let wrapped = serde_json::json!({
                                "hirari_project_checksum": checksum,
                                "hirari_project_modified_ns": modified_ns.to_string(),
                                "notes": notes_value,
                            });
                            if let Ok(wrapped_bytes) = serde_json::to_vec(&wrapped) {
                                // The Core project remains recoverable if optional
                                // UI metadata cannot be wrapped. Recovery rejects
                                // untagged backups and falls back to Core MIDI.
                                let _ =
                                    Self::write_sidecar_atomically(&midi_backup, &wrapped_bytes);
                            }
                        }
                    }
                }
            }
        }
        // Rust marker edits reach the ARUA writer only through the
        // arrangement document — sync them in before the native save
        // snapshots that document (round-36 table conversion).
        self.sync_rust_markers_to_arrangement_document();
        let saved = self.engine_opt().is_some_and(|e| e.save_project(path))
            && self.save_comping_sidecar(path)
            && self.save_midi_sidecar(path)
            && ui_midi_notes_json
                .map(|json| Self::save_ui_midi_notes_sidecar(path, json))
                .unwrap_or(true);
        let verified = saved
            && self.project_generation() == save_generation
            && std::fs::metadata(path)
                .map(|meta| meta.is_file() && meta.len() > 0)
                .unwrap_or(false)
            && std::fs::read_to_string(Self::comping_sidecar_path(path))
                .ok()
                .and_then(|value| serde_json::from_str::<serde_json::Value>(&value).ok())
                .is_some()
            && std::fs::read_to_string(Self::midi_sidecar_path(path))
                .ok()
                .and_then(|value| serde_json::from_str::<serde_json::Value>(&value).ok())
                .is_some()
            && ui_midi_notes_json.is_none_or(|_| {
                std::fs::read_to_string(format!("{path}.midi.json"))
                    .ok()
                    .and_then(|value| serde_json::from_str::<serde_json::Value>(&value).ok())
                    .is_some()
            });
        if verified {
            return true;
        }

        // A native writer or either sidecar can fail after the primary has
        // already been replaced. Restore the previous disk generation while
        // keeping the user's current in-memory edits available for another
        // save attempt.
        if had_primary {
            let backup = format!("{path}.bak.1");
            let _ =
                copy_file_atomic_replace(std::path::Path::new(&backup), std::path::Path::new(path));
        } else {
            let _ = std::fs::remove_file(path);
        }
        for (backup, existed) in sidecar_backups {
            let sidecar = backup
                .to_string_lossy()
                .strip_suffix(".bak.1")
                .map(std::path::PathBuf::from);
            if let Some(sidecar) = sidecar {
                if existed {
                    if sidecar
                        .extension()
                        .is_some_and(|extension| extension == "json")
                        && sidecar.to_string_lossy().ends_with(".midi.json")
                    {
                        let _ = Self::restore_ui_midi_sidecar_backup(&backup, &sidecar);
                    } else {
                        let _ = copy_file_atomic_replace(&backup, &sidecar);
                    }
                } else {
                    let _ = std::fs::remove_file(sidecar);
                }
            }
        }
        false
    }

    fn save_ui_midi_notes_sidecar(path: &str, notes_json: &str) -> bool {
        let sidecar = PathBuf::from(format!("{path}.midi.json"));
        let temporary = Self::sidecar_temp_path(&sidecar);
        let Ok(mut file) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        else {
            return false;
        };
        use std::io::Write;
        if file.write_all(notes_json.as_bytes()).is_err() || file.sync_all().is_err() {
            let _ = std::fs::remove_file(&temporary);
            return false;
        }
        if std::fs::rename(&temporary, &sidecar).is_err() {
            let _ = std::fs::remove_file(&temporary);
            return false;
        }
        sync_sidecar_parent(&sidecar)
    }

    fn write_sidecar_atomically(path: &Path, data: &[u8]) -> bool {
        let temporary = Self::sidecar_temp_path(path);
        let Ok(mut file) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        else {
            return false;
        };
        use std::io::Write;
        if file.write_all(data).is_err() || file.sync_all().is_err() {
            let _ = std::fs::remove_file(&temporary);
            return false;
        }
        if std::fs::rename(&temporary, path).is_err() {
            let _ = std::fs::remove_file(&temporary);
            return false;
        }
        sync_sidecar_parent(path)
    }

    fn restore_ui_midi_sidecar_backup(backup: &Path, destination: &Path) -> bool {
        let Ok(bytes) = std::fs::read(backup) else {
            return false;
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return copy_file_atomic_replace(backup, destination);
        };
        let Some(notes) = value
            .get("hirari_project_checksum")
            .and_then(serde_json::Value::as_u64)
            .and_then(|_| value.get("notes"))
        else {
            return copy_file_atomic_replace(backup, destination);
        };
        let Ok(notes) = serde_json::to_vec(notes) else {
            return false;
        };
        Self::write_sidecar_atomically(destination, &notes)
    }

    /// Split an audio region at both sides of each sufficiently long silent run.
    /// Boundaries are applied from right to left so the original region remains a
    /// stable left-hand target while native IDs are allocated for the right side.
    pub fn split_region_at_silence(
        &self,
        tid: u32,
        rid: u32,
        samples: &[f32],
        threshold: f32,
        min_length: usize,
    ) -> u32 {
        if tid == 0
            || rid == 0
            || !threshold.is_finite()
            || !(0.0..=1.0).contains(&threshold)
            || min_length == 0
        {
            return 0;
        }
        let Ok(layout) = serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
        else {
            return 0;
        };
        let Some(region) = layout.as_array().and_then(|tracks| {
            tracks.iter().find_map(|track| {
                track
                    .get("regions")
                    .and_then(serde_json::Value::as_array)
                    .and_then(|regions| {
                        regions.iter().find(|region| {
                            region.get("id").and_then(serde_json::Value::as_u64) == Some(rid as u64)
                        })
                    })
            })
        }) else {
            return 0;
        };
        let region_start = region
            .get("start")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let region_length = region
            .get("length")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(samples.len() as u64);
        let mut boundaries =
            crate::silence_detector::detect_silence(samples, threshold, min_length)
                .into_iter()
                .flat_map(|range| {
                    let start = range.start as u64;
                    let end = start.saturating_add(range.length as u64);
                    [start, end]
                })
                .filter(|offset| *offset > 0 && *offset < region_length)
                .map(|offset| region_start.saturating_add(offset))
                .collect::<Vec<_>>();
        boundaries.sort_unstable();
        boundaries.dedup();
        let mut applied = 0;
        for sample in boundaries.into_iter().rev() {
            if self.split_region(tid, rid, self.samples_to_beats(sample)) {
                applied += 1;
            }
        }
        applied
    }

    /// `split_region_at_silence` over the region's own decoded source
    /// audio: reads the track-scoped layout entry for the source
    /// offset/length, decodes the full source file on the engine side,
    /// slices the region window (linear-resampling when the file rate
    /// differs from the project rate), and applies every silence
    /// boundary inside one undo transaction. Looped, reversed, or
    /// warped regions have no single-pass source window and refuse.
    pub fn split_region_at_silence_auto(
        &self,
        tid: u32,
        rid: u32,
        threshold: f32,
        min_length_samples: usize,
    ) -> u32 {
        if tid == 0
            || rid == 0
            || !threshold.is_finite()
            || !(0.0..=1.0).contains(&threshold)
            || min_length_samples == 0
        {
            return 0;
        }
        let Ok(layout) = serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
        else {
            return 0;
        };
        let region = layout
            .as_array()
            .and_then(|tracks| {
                tracks.iter().find(|track| {
                    track.get("id").and_then(serde_json::Value::as_u64) == Some(tid as u64)
                })
            })
            .and_then(|track| {
                track
                    .get("regions")
                    .and_then(serde_json::Value::as_array)
                    .and_then(|regions| {
                        regions.iter().find(|region| {
                            region.get("id").and_then(serde_json::Value::as_u64) == Some(rid as u64)
                        })
                    })
            })
            .cloned();
        let Some(region) = region else {
            return 0;
        };
        let unsupported = region
            .get("loop_count")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1)
            != 1
            || region
                .get("reverse")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
            || (region
                .get("warp_ratio")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(1.0)
                - 1.0)
                .abs()
                > 1.0e-9;
        if unsupported {
            return 0;
        }
        let region_length = region
            .get("len")
            .or_else(|| region.get("length"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize;
        let source_offset = region
            .get("source_offset")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize;
        let Some(engine) = self.engine_opt() else {
            return 0;
        };
        let host = crate::audio_engine_delegate_ext::host(engine);
        let Some((source, file_rate)) = crate::region_audio::region_source_mono_samples(host, tid, rid)
        else {
            return 0;
        };
        if source_offset >= source.len() {
            return 0;
        }
        let window_end = if region_length == 0 {
            source.len()
        } else {
            source.len().min(source_offset.saturating_add(region_length))
        };
        let mut window: Vec<f32> = source[source_offset..window_end].to_vec();
        let project_rate = self.get_sample_rate();
        if file_rate > 0.0 && project_rate > 0.0 && (file_rate - project_rate).abs() > 0.5 {
            let ratio = project_rate / file_rate;
            let out_len = ((window.len() as f64) * ratio) as usize;
            let mut resampled = Vec::with_capacity(out_len);
            for index in 0..out_len {
                let position = index as f64 / ratio;
                let base = position.floor() as usize;
                let fraction = (position - base as f64) as f32;
                let current = window.get(base).copied().unwrap_or(0.0);
                let next = window.get(base + 1).copied().unwrap_or(current);
                resampled.push(current + (next - current) * fraction);
            }
            window = resampled;
        }
        self.begin_undo_transaction("Split Region at Silence");
        let applied = self.split_region_at_silence(tid, rid, &window, threshold, min_length_samples);
        if applied > 0 {
            self.end_undo_transaction();
        } else {
            self.abort_undo_transaction();
        }
        applied
    }

    /// Slices a region at every stored hitpoint, converting each source
    /// sample to its timeline offset and applying the cuts right-to-left
    /// inside one undo transaction. Looped, reversed, warped, locked,
    /// or warp-marked regions refuse, as does a region whose converted
    /// offsets do not form valid non-empty slices. The hitpoint mirror
    /// is deliberately left untouched: the points still describe the
    /// original region's source window after undo, and the new right
    /// pieces simply carry no hitpoints of their own.
    pub fn slice_region_at_hitpoints(
        &self,
        tid: u32,
        rid: u32,
        crossfade: f32,
    ) -> Option<usize> {
        if tid == 0
            || rid == 0
            || !crossfade.is_finite()
            || !(0.0..=1.0).contains(&crossfade)
        {
            return None;
        }
        let window = self.hitpoint_region_window(tid, rid)?;
        if window.locked || window.unsupported() || window.has_warp_markers || window.len == 0 {
            return None;
        }
        let timeline_rate = self.get_sample_rate();
        let source_rate = if window.source_sample_rate > 0.0 {
            window.source_sample_rate
        } else {
            timeline_rate
        };
        let spf = crate::region_edit_host::source_frames_per_timeline_frame(
            window.warp_ratio,
            source_rate,
            timeline_rate,
        );
        if !spf.is_finite() || spf <= 0.0 {
            return None;
        }
        let mut offsets: Vec<u64> = self
            .region_hitpoints(tid, rid)
            .iter()
            .filter_map(|hitpoint| {
                let relative = hitpoint.source_sample.checked_sub(window.source_offset)?;
                let offset = (relative as f64 / spf).round();
                if !offset.is_finite() || offset <= 0.0 {
                    return None;
                }
                let offset = offset as u64;
                (offset < window.len).then_some(offset)
            })
            .collect();
        offsets.sort_unstable();
        offsets.dedup();
        if offsets.is_empty() {
            return None;
        }
        crate::slicing::SlicingOrchestrator::new().slice_ranges(window.len, &offsets)?;
        self.begin_undo_transaction("Slice Region at Hitpoints");
        let mut applied = 0usize;
        for offset in offsets.iter().rev() {
            let Some(absolute) = window.start.checked_add(*offset) else {
                let _ = self.abort_undo_transaction();
                return None;
            };
            let right_id = self.split_region_at_sample_with_right_id(tid, rid, absolute);
            if right_id == 0 {
                let _ = self.abort_undo_transaction();
                return None;
            }
            applied += 1;
            if crossfade > 0.0
                && !(self.set_region_fades(tid, right_id, crossfade, 0.0)
                    && self.set_region_fades(tid, rid, 0.0, crossfade))
            {
                let _ = self.abort_undo_transaction();
                return None;
            }
        }
        if applied > 0 {
            self.end_undo_transaction();
            Some(applied)
        } else {
            let _ = self.abort_undo_transaction();
            None
        }
    }

    pub fn slice_region_at_hitpoints_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        crossfade: f32,
    ) -> String {
        match self.slice_region_at_hitpoints(tid, rid, crossfade) {
            Some(cuts) => serde_json::json!({
                "ok": true,
                "operation": "slice_region_at_hitpoints",
                "track_id": tid,
                "region_id": rid,
                "cuts": cuts,
                "hitpoint_count": self.region_hitpoints(tid, rid).len(),
            })
            .to_string(),
            None => serde_json::json!({
                "ok": false,
                "code": "hitpoint_rejected",
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string(),
        }
    }

    /// Splits a region and applies a symmetric non-destructive crossfade at
    /// the new boundary by resolving the native-created right region ID.
    pub fn split_region_with_auto_crossfade(
        &self,
        tid: u32,
        rid: u32,
        beat: f64,
        ratio: f32,
    ) -> bool {
        if tid == 0
            || rid == 0
            || !beat.is_finite()
            || beat <= 0.0
            || !ratio.is_finite()
            || !(0.0..=1.0).contains(&ratio)
        {
            return false;
        }
        let split_samples = self.beats_to_samples(beat);
        let right_id = self.split_region_at_sample_with_right_id(tid, rid, split_samples);
        right_id != 0
            && self.set_region_fades(tid, right_id, ratio, 0.0)
            && self.set_region_fades(tid, rid, 0.0, ratio)
    }
    /// Structured counterpart to the legacy bool API. This keeps existing UI
    /// callers compatible while giving CLI/automation callers a stable error
    /// code instead of an information-losing false value.
    pub fn save_project_diagnostic_json(&self, path: &str) -> String {
        let result = if path.trim().is_empty() {
            Err(crate::bridge_error::BridgeError::new(
                "invalid_path",
                "project path must not be empty",
            ))
        } else if self.save_project(path) {
            Ok(serde_json::json!({
                "ok": true,
                "path": path,
                "generation": self.project_generation(),
            }))
        } else {
            Err(crate::bridge_error::BridgeError::new(
                "project_save_failed",
                "project or sidecar publication failed",
            )
            .retryable(true)
            .at_generation(self.project_generation()))
        };
        match result {
            Ok(value) => value.to_string(),
            Err(error) => serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"serialization_error\"}".to_owned()),
        }
    }
    pub fn load_project(&self, path: &str) -> bool {
        // The Rust ProjectDocument is the current project format. Keep the
        // native reader only as an import path for older ARUA project files.
        // Looking at the first non-whitespace byte avoids parsing every native
        // file twice while still rejecting malformed JSON as a JSON project.
        if first_non_whitespace_byte(std::path::Path::new(path)) == Some(b'{') {
            return self.load_project_v2(path).is_ok();
        }
        self.load_project_with_outcome(path).is_ok()
    }

    fn load_project_with_outcome(&self, path: &str) -> Result<(), ProjectLoadFailure> {
        self.load_project_with_outcome_cancellable(
            path,
            &std::sync::atomic::AtomicBool::new(false),
        )
    }

    /// Clears the marker, chord, key-event, repeat-section,
    /// drum-lane, and comping undo/redo histories (mirroring the v2
    /// finalize tail): a legacy-load or backup-restore success
    /// replaces the open project, so an entry recorded against the
    /// previous project's tables must not survive — at native depth
    /// 0 `undo()` pops it unconditionally and installs the stale
    /// `before` table into the new project. All twelve locks are
    /// taken before any is cleared, so a poisoned lock refuses the
    /// clear with every history untouched and the caller flows
    /// through its rollback tail (the finalize pattern: poisoned
    /// history lock → load error) instead of publishing a
    /// half-cleared state. Lock order matches `undo()`'s nesting
    /// (each history before its redo stack).
    ///
    /// Only the histories are cleared: the ARUA container carries no
    /// Rust marker/chord tables to restore from (its tail markers are
    /// the native arrangement document's sample/name/color rows,
    /// loaded engine-side, and chord events are absent entirely), so
    /// the tables themselves keep their pre-load contents — the
    /// pre-existing legacy table gap, deliberately not papered over
    /// by inventing document fields. (Comping state itself IS
    /// restored from the sidecar on these paths; only its undo
    /// history is project-A-relative and must not carry over.)
    fn clear_marker_chord_comping_histories(&self) -> bool {
        let Ok(mut chord_history) = self.chord_history.lock() else {
            return false;
        };
        let Ok(mut chord_redo_history) = self.chord_redo_history.lock() else {
            return false;
        };
        let Ok(mut marker_history) = self.marker_history.lock() else {
            return false;
        };
        let Ok(mut marker_redo_history) = self.marker_redo_history.lock() else {
            return false;
        };
        let Ok(mut key_event_history) = self.key_event_history.lock() else {
            return false;
        };
        let Ok(mut key_event_redo_history) = self.key_event_redo_history.lock() else {
            return false;
        };
        let Ok(mut repeat_section_history) = self.repeat_section_history.lock() else {
            return false;
        };
        let Ok(mut repeat_section_redo_history) =
            self.repeat_section_redo_history.lock()
        else {
            return false;
        };
        let Ok(mut drum_lane_history) = self.drum_lane_history.lock() else {
            return false;
        };
        let Ok(mut drum_lane_redo_history) = self.drum_lane_redo_history.lock() else {
            return false;
        };
        let Ok(mut comping_history) = self.comping_history.lock() else {
            return false;
        };
        let Ok(mut comping_redo_history) = self.comping_redo_history.lock() else {
            return false;
        };
        chord_history.clear();
        chord_redo_history.clear();
        marker_history.clear();
        marker_redo_history.clear();
        key_event_history.clear();
        key_event_redo_history.clear();
        repeat_section_history.clear();
        repeat_section_redo_history.clear();
        drum_lane_history.clear();
        drum_lane_redo_history.clear();
        comping_history.clear();
        comping_redo_history.clear();
        true
    }
}
