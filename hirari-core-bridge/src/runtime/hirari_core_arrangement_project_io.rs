fn first_non_whitespace_byte(path: &std::path::Path) -> Option<u8> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut byte = [0u8; 1];
    loop {
        let read = std::io::Read::read(&mut file, &mut byte).ok()?;
        if read == 0 {
            return None;
        }
        if !byte[0].is_ascii_whitespace() {
            return Some(byte[0]);
        }
    }
}

fn has_arua_project_header(path: &std::path::Path) -> bool {
    if !std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() >= 8) {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; 4];
    std::io::Read::read_exact(&mut file, &mut header).is_ok() && &header == b"ARUA"
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectLoadFailure {
    InvalidPath,
    ProjectNotFound,
    CheckpointFailed,
    ProjectRejected,
    RollbackFailed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectTransactionLockFailure {
    Poisoned,
    Cancelled,
}

/// Acquire the project-transaction lock with cancellation: while a
/// holder is busy, poll `try_lock` (5 ms between tries — the pacing
/// the load-worker poll loops in `hirari_core_project_load_worker`
/// tests use) and bail out as soon as `cancel` is set instead of
/// blocking until the holder finishes, so a cancelled load exits
/// promptly without acquiring the lock or starting hydration. An
/// uncancelled waiter acquires exactly like the blocking `lock()`
/// it replaces: precisely one holder at a time, no lost lock to a
/// racing second loader. Poison surfaces on the first `try_lock`,
/// exactly as `lock()` surfaces it, so callers keep their existing
/// refusal (the v2 load's "project transaction lock poisoned" /
/// the legacy paths' `ProjectRejected`) instead of recovering the
/// guard. A cancel observed just as the lock frees still drops the
/// guard and reports `Cancelled`, mirroring the acquire-then-check
/// boundary the loaders already had after `lock()`.
pub(crate) fn lock_project_transaction_cancellable<'mutex>(
    mutex: &'mutex std::sync::Mutex<()>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<std::sync::MutexGuard<'mutex, ()>, ProjectTransactionLockFailure> {
    loop {
        match mutex.try_lock() {
            Ok(guard) => {
                if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    drop(guard);
                    return Err(ProjectTransactionLockFailure::Cancelled);
                }
                return Ok(guard);
            }
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err(ProjectTransactionLockFailure::Poisoned);
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    return Err(ProjectTransactionLockFailure::Cancelled);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }
}

pub(crate) fn project_load_rollback_complete(
    native_restored: bool,
    comping_restored: bool,
    midi_restored: bool,
) -> bool {
    native_restored && comping_restored && midi_restored
}

pub(crate) fn project_load_failure_code(failure: ProjectLoadFailure) -> &'static str {
    match failure {
        ProjectLoadFailure::InvalidPath => "invalid_path",
        ProjectLoadFailure::ProjectNotFound => "project_not_found",
        ProjectLoadFailure::CheckpointFailed => "project_load_checkpoint_failed",
        ProjectLoadFailure::ProjectRejected => "project_load_failed",
        ProjectLoadFailure::RollbackFailed => "project_load_rollback_failed",
        ProjectLoadFailure::Cancelled => "project_load_cancelled",
    }
}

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

    /// Restores the Rust marker/chord TABLES after a legacy/backup
    /// success (round-36 gap closure; histories already cleared by
    /// the gate above):
    /// - Chords: ARUA carries none, so the previous project's chord
    ///   table is cleared outright — leaving it would show project
    ///   A's chords in B and persist them into B's next v2 save.
    /// - Markers: converted from the decoded native tail markers
    ///   (sample/name/color:u32) — sequential ids in sample order,
    ///   beat via the freshly loaded tempo map, color low 24 bits
    ///   as `#rrggbb`, point markers (ARUA has no ranges). Entries
    ///   failing MarkerContract validation (empty/oversize names)
    ///   are skipped with a warn, never failing the load. A decode
    ///   that disagrees with the just-succeeded native load also
    ///   only warns (table keeps pre-load contents — the strictly
    ///   worse fallback, logged loudly).
    /// Conversion goes through `restore_markers_json` (the
    /// non-recording boundary), so load undo semantics are unchanged.
    fn restore_legacy_tables_after_load(&self, path: &str) {
        self.chord_track.lock_recover().clear();
        let state = crate::native_project_load(path);
        if !state.valid {
            log::warn!(
                "legacy load of {path}: native re-decode invalid after successful load; \
                 Rust marker table keeps pre-load contents"
            );
            return;
        }
        let mut native = state.markers.clone();
        native.sort_by_key(|marker| marker.sample);
        let mut converted = Vec::with_capacity(native.len());
        for marker in &native {
            let candidate = crate::project_contracts::MarkerContract {
                id: 1,
                label: marker.name.clone(),
                beat: self.samples_to_beats(marker.sample),
                color: format!("#{:06x}", marker.color & 0x00FF_FFFF),
                end_beat: None,
            };
            match candidate.validate() {
                Ok(()) => converted.push(candidate),
                Err(error) => {
                    log::warn!(
                        "skipping legacy marker {:?} at sample {}: {error}",
                        marker.name,
                        marker.sample
                    );
                }
            }
        }
        for (index, marker) in converted.iter_mut().enumerate() {
            marker.id = index as u32 + 1;
        }
        match serde_json::to_string(&converted) {
            Ok(json) => {
                self.restore_markers_json(&json);
            }
            Err(error) => {
                log::warn!("legacy marker conversion serialization failed: {error}");
            }
        }
    }

    /// Pushes the Rust marker table into the native arrangement
    /// document before a legacy save (round-36): the ARUA writer
    /// encodes markers from the arrangement document, so Rust-side
    /// edits (drag/rename from the markers card) would otherwise be
    /// lost on legacy save. Ranged markers persist as their start
    /// point (ARUA has no ranges — declared format limitation).
    /// Best-effort by design: no engine/no arrangement handle → the
    /// native markers simply stay as they were.
    fn sync_rust_markers_to_arrangement_document(&self) {
        let Some(engine) = self.engine_opt() else {
            return;
        };
        let arrangement = crate::engine_session::handle_of_host(
            crate::audio_engine_delegate_ext::host(engine),
            crate::engine_session::H_ARRANGEMENT_DOCUMENT,
        );
        if arrangement.is_null() {
            return;
        }
        let markers: Vec<crate::project_contracts::MarkerContract> =
            self.markers.lock_recover().iter().cloned().collect();
        unsafe {
            crate::arrangement_document::hirari_arrangement_document_reset_markers(arrangement);
        }
        for marker in &markers {
            let color = u32::from_str_radix(marker.color.trim_start_matches('#'), 16)
                .map(|value| value & 0x00FF_FFFF)
                .unwrap_or(0);
            let sample = self.beats_to_samples(marker.beat);
            unsafe {
                crate::arrangement_document::hirari_arrangement_document_upsert_marker(
                    arrangement,
                    sample,
                    marker.label.as_ptr(),
                    marker.label.len(),
                    color,
                );
            }
        }
    }

    /// Legacy ARUA load with boundary cancellation: the flag is
    /// checked at entry, while waiting for the project-transaction
    /// lock (a cancelled waiter never acquires it), after the
    /// rollback checkpoint (nothing
    /// mutated yet), and between/after the native-load and sidecar
    /// stages. A cancel observed after mutation flows through the
    /// same rollback tail as a load failure and reports `Cancelled`
    /// only when rollback completed. The native reader and the
    /// checkpoint save themselves remain uninterruptible.
    pub(crate) fn load_project_with_outcome_cancellable(
        &self,
        path: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<(), ProjectLoadFailure> {
        let _project_transaction =
            match lock_project_transaction_cancellable(&self.project_transaction, cancel) {
                Ok(guard) => guard,
                Err(ProjectTransactionLockFailure::Poisoned) => {
                    return Err(ProjectLoadFailure::ProjectRejected);
                }
                Err(ProjectTransactionLockFailure::Cancelled) => {
                    return Err(ProjectLoadFailure::Cancelled);
                }
            };
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(ProjectLoadFailure::Cancelled);
        }
        if path.trim().is_empty() {
            return Err(ProjectLoadFailure::InvalidPath);
        }
        if !std::fs::metadata(path)
            .map(|meta| meta.is_file() && meta.len() > 0)
            .unwrap_or(false)
        {
            return Err(ProjectLoadFailure::ProjectNotFound);
        }
        // Validate optional sidecars before mutating the native graph. Missing
        // sidecars remain backward-compatible and mean an empty collection;
        // malformed sidecars must never leave the project half-loaded.
        for sidecar in [
            Self::comping_sidecar_path(path),
            Self::midi_sidecar_path(path),
        ] {
            if !sidecar.is_file() {
                continue;
            }
            let Ok(contents) = std::fs::read_to_string(&sidecar) else {
                return Err(ProjectLoadFailure::ProjectRejected);
            };
            if serde_json::from_str::<serde_json::Value>(&contents).is_err() {
                return Err(ProjectLoadFailure::ProjectRejected);
            }
        }
        let Some(engine) = self.engine_opt() else {
            return Err(ProjectLoadFailure::ProjectRejected);
        };
        let rollback_path = std::env::temp_dir().join(format!(
            "hirari-load-rollback-{}-{}.native",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        let rollback_path_text = rollback_path.to_string_lossy().into_owned();
        if !engine.save_project(&rollback_path_text) {
            let _ = std::fs::remove_file(&rollback_path);
            return Err(ProjectLoadFailure::CheckpointFailed);
        }
        let previous_comping = self.comping_snapshot_json();
        let previous_midi = self.midi_events_json();
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = std::fs::remove_file(&rollback_path);
            return Err(ProjectLoadFailure::Cancelled);
        }
        let mut cancelled = false;
        let mut stage_ok = engine.load_project(path);
        if stage_ok {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                cancelled = true;
                stage_ok = false;
            } else {
                stage_ok = self.load_comping_sidecar(path);
            }
        }
        if stage_ok {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                cancelled = true;
                stage_ok = false;
            } else {
                stage_ok = self.load_midi_sidecar(path);
            }
        }
        if stage_ok && cancel.load(std::sync::atomic::Ordering::SeqCst) {
            cancelled = true;
            stage_ok = false;
        }
        if stage_ok && !self.clear_marker_chord_comping_histories() {
            // Poisoned history lock: refuse through the rollback
            // tail below (finalize's rollback_error pattern). The
            // clear is all-or-nothing and runs before any tail
            // mutation, so the rollback leaves the outgoing
            // project's histories and stashes untouched.
            stage_ok = false;
        }
        if stage_ok {
            // Convert the loaded project's native markers into the
            // Rust table and clear the (format-absent) chord table —
            // see restore_legacy_tables_after_load.
            self.restore_legacy_tables_after_load(path);
            // Legacy loads carry no stashed GUI blobs; drop any from
            // a previous project so they cannot overlay this one.
            if let Ok(mut stash) = self.plugin_gui_state_stash.lock() {
                stash.clear();
            }
            if let Ok(mut pending) = self.plugin_gui_state_stash_pending.lock() {
                pending.clear();
            }
            if let Ok(mut stash) = self.plugin_editor_open_stash.lock() {
                stash.clear();
            }
            if let Ok(mut pending) = self.plugin_editor_open_stash_pending.lock() {
                pending.clear();
            }
            self.bump_load_generation();
            self.release_unsaved_recordings();
            if let Ok(mut history) = self.midi_lyric_history.lock() {
                history.clear();
            }
            // The ARUA container carries no note fields, so the notes now in
            // Core belong to whatever was open before this load. Leaving them
            // in place showed the previous project's piano roll in this one,
            // and the next save would have written them into a project that
            // never contained them. Clients that do have a note source (the
            // UI reads `<project>.midi.json`) re-hydrate right after this
            // call returns.
            self.clear_midi_notes();
            let _ = std::fs::remove_file(&rollback_path);
            return Ok(());
        }

        // A sidecar failure must not leave the native graph or either
        // auxiliary state store half-hydrated. Restore all three snapshots
        // before exposing the failed load to callers.
        let native_restored = engine.load_project(&rollback_path_text);
        let comping_restored = self.restore_comping_snapshot_json(&previous_comping);
        let midi_restored = self.set_midi_events_json(&previous_midi);
        let _ = std::fs::remove_file(&rollback_path);
        if project_load_rollback_complete(native_restored, comping_restored, midi_restored) {
            // The rollback reload recreated the sandbox workers
            // detached; bump so the editor-open envelope differs from
            // the pre-load one and the UI re-attaches the previous
            // project's editors (their stash was never cleared: the
            // clear above runs only on the success path).
            self.bump_load_generation();
            if cancelled {
                Err(ProjectLoadFailure::Cancelled)
            } else {
                Err(ProjectLoadFailure::ProjectRejected)
            }
        } else {
            Err(ProjectLoadFailure::RollbackFailed)
        }
    }

    pub fn load_project_diagnostic_json(&self, path: &str) -> String {
        self.load_project_diagnostic_json_cancellable(
            path,
            &std::sync::atomic::AtomicBool::new(false),
        )
    }

    /// Diagnostic form of the cancellable legacy load: same JSON
    /// contract as [`Self::load_project_diagnostic_json`], but a set
    /// `cancel` flag surfaces as the `project_load_cancelled`
    /// diagnostic (retryable: false) instead of being unreachable.
    pub fn load_project_diagnostic_json_cancellable(
        &self,
        path: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> String {
        let result = match self.load_project_with_outcome_cancellable(path, cancel) {
            Ok(()) => Ok(serde_json::json!({
                "ok": true,
                "path": path,
                "generation": self.project_generation(),
            })),
            Err(ProjectLoadFailure::InvalidPath) => Err(crate::bridge_error::BridgeError::new(
                "invalid_path",
                "project path must not be empty",
            )),
            Err(ProjectLoadFailure::ProjectNotFound) => Err(crate::bridge_error::BridgeError::new(
                "project_not_found",
                "project file does not exist",
            )),
            Err(ProjectLoadFailure::CheckpointFailed) => {
                Err(crate::bridge_error::BridgeError::new(
                    project_load_failure_code(ProjectLoadFailure::CheckpointFailed),
                    "could not checkpoint the active session before loading",
                )
                .retryable(true)
                .at_generation(self.project_generation()))
            }
            Err(ProjectLoadFailure::RollbackFailed) => Err(crate::bridge_error::BridgeError::new(
                project_load_failure_code(ProjectLoadFailure::RollbackFailed),
                "project loading failed and the previous session could not be fully restored",
            )
            .retryable(true)
            .at_generation(self.project_generation())),
            Err(ProjectLoadFailure::Cancelled) => Err(crate::bridge_error::BridgeError::new(
                project_load_failure_code(ProjectLoadFailure::Cancelled),
                "project load cancelled",
            )
            .retryable(false)
            .at_generation(self.project_generation())),
            Err(ProjectLoadFailure::ProjectRejected) => Err(crate::bridge_error::BridgeError::new(
                "project_load_failed",
                "project or sidecar hydration failed",
            )
            .retryable(false)
            .at_generation(self.project_generation())),
        };
        match result {
            Ok(value) => value.to_string(),
            Err(error) => serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"serialization_error\"}".to_owned()),
        }
    }

    /// Returns valid on-disk recovery generations as JSON so the UI can show
    /// recoverable snapshots without duplicating filesystem scanning logic.
    pub fn recovery_candidates_json(&self, path: &str) -> String {
        if path.trim().is_empty() {
            return "[]".to_owned();
        }
        crate::persistence::PersistenceOrchestrator::recovery_candidates(path)
            .ok()
            .and_then(|candidates| serde_json::to_string(&candidates).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Loads one validated backup generation into the native engine. The
    /// generation is numeric, so callers cannot make this API escape the
    /// project's own `.bak.N` recovery set.
    pub fn restore_project_backup(&self, path: &str, generation: u32) -> bool {
        self.restore_project_backup_cancellable(
            path,
            generation,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .is_ok()
    }

    /// Cancellable backup restore with the same boundary semantics as
    /// `load_project_with_outcome_cancellable`: the flag is checked at
    /// entry (before the `.before-restore` snapshot, so a pre-cancelled
    /// call is side-effect free), while waiting for the
    /// project-transaction lock (a cancelled waiter never acquires
    /// it), after the rollback checkpoint
    /// (nothing mutated yet), and between/after the native-load and
    /// sidecar stages. A cancel observed after mutation flows through
    /// the same rollback tail as a restore failure and reports
    /// `Cancelled` only when rollback completed. JSON (v2) candidates
    /// divert to the cancellable v2 load. The native reader and the
    /// checkpoint save themselves remain uninterruptible.
    pub(crate) fn restore_project_backup_cancellable(
        &self,
        path: &str,
        generation: u32,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<(), ProjectLoadFailure> {
        self.restore_project_backup_cancellable_with_progress(
            path,
            generation,
            cancel,
            &|_, _| {},
        )
    }

    /// Progress-reporting variant: `report(done, total)` is called at
    /// stage boundaries. Legacy ARUA candidates report in thirds
    /// (checkpoint, native load, sidecars); JSON candidates forward
    /// the v2 load's own unit reports.
    pub(crate) fn restore_project_backup_cancellable_with_progress(
        &self,
        path: &str,
        generation: u32,
        cancel: &std::sync::atomic::AtomicBool,
        report: &(dyn Fn(u32, u32) + Send + Sync),
    ) -> Result<(), ProjectLoadFailure> {
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(ProjectLoadFailure::Cancelled);
        }
        if path.trim().is_empty() {
            return Err(ProjectLoadFailure::InvalidPath);
        }
        let Ok(candidates) = crate::persistence::PersistenceOrchestrator::recovery_candidates(path)
        else {
            return Err(ProjectLoadFailure::ProjectNotFound);
        };
        let Some(candidate) = candidates
            .into_iter()
            .find(|candidate| candidate.generation == generation)
        else {
            return Err(ProjectLoadFailure::ProjectNotFound);
        };
        // Preserve the currently open project before any restore is attempted.
        // A restore request can fail after this point (an unreadable or
        // unrecognized candidate, a sidecar that will not parse, or a failure
        // inside the native loader), and the user must always be able to get
        // back to the project they had open. Take the snapshot before the
        // candidate is inspected so it exists for every restore attempt that
        // reaches this point, not only for the ones that get far enough to
        // mutate engine state.
        let current_path = std::path::Path::new(path);
        if current_path.is_file() {
            let before_restore = std::path::PathBuf::from(format!("{path}.before-restore"));
            let _ = std::fs::copy(current_path, before_restore);
        }
        if first_non_whitespace_byte(&candidate.path) == Some(b'{') {
            return self
                .load_project_v2_cancellable_with_progress(
                    candidate.path.to_string_lossy().as_ref(),
                    cancel,
                    report,
                )
                .map_err(|_| {
                    if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                        ProjectLoadFailure::Cancelled
                    } else {
                        ProjectLoadFailure::ProjectRejected
                    }
                });
        }
        if !has_arua_project_header(&candidate.path) {
            return Err(ProjectLoadFailure::ProjectRejected);
        }
        let _project_transaction =
            match lock_project_transaction_cancellable(&self.project_transaction, cancel) {
                Ok(guard) => guard,
                Err(ProjectTransactionLockFailure::Poisoned) => {
                    return Err(ProjectLoadFailure::ProjectRejected);
                }
                Err(ProjectTransactionLockFailure::Cancelled) => {
                    return Err(ProjectLoadFailure::Cancelled);
                }
            };
        let Some(engine) = self.engine_opt() else {
            return Err(ProjectLoadFailure::ProjectRejected);
        };
        let candidate_comping_path = format!("{path}.comping.json.bak.{generation}");
        let candidate_midi_path = format!("{path}.midi-events.json.bak.{generation}");
        let candidate_comping = match std::fs::read_to_string(candidate_comping_path) {
            Ok(value) if serde_json::from_str::<serde_json::Value>(&value).is_ok() => value,
            Ok(_) => return Err(ProjectLoadFailure::ProjectRejected),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                "{\"takes\":[],\"current_comp\":[]}".to_owned()
            }
            Err(_) => return Err(ProjectLoadFailure::ProjectRejected),
        };
        let candidate_midi = match std::fs::read_to_string(candidate_midi_path) {
            Ok(value) if serde_json::from_str::<serde_json::Value>(&value).is_ok() => value,
            Ok(_) => return Err(ProjectLoadFailure::ProjectRejected),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "[]".to_owned(),
            Err(_) => return Err(ProjectLoadFailure::ProjectRejected),
        };
        let rollback_path = std::env::temp_dir().join(format!(
            "hirari-backup-restore-{}-{}.native",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        let rollback_path_text = rollback_path.to_string_lossy().into_owned();
        if !engine.save_project(&rollback_path_text) {
            let _ = std::fs::remove_file(&rollback_path);
            return Err(ProjectLoadFailure::CheckpointFailed);
        }
        let previous_comping = self.comping_snapshot_json();
        let previous_midi = self.midi_events_json();
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = std::fs::remove_file(&rollback_path);
            return Err(ProjectLoadFailure::Cancelled);
        }
        report(1, 3);
        let mut cancelled = false;
        let mut stage_ok = engine.load_project(candidate.path.to_string_lossy().as_ref());
        if stage_ok {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                cancelled = true;
                stage_ok = false;
            } else {
                report(2, 3);
                stage_ok = self.restore_comping_snapshot_json(&candidate_comping);
            }
        }
        if stage_ok {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                cancelled = true;
                stage_ok = false;
            } else {
                stage_ok = self.set_midi_events_json(&candidate_midi);
            }
        }
        if stage_ok && cancel.load(std::sync::atomic::Ordering::SeqCst) {
            cancelled = true;
            stage_ok = false;
        }
        if stage_ok && !self.clear_marker_chord_comping_histories() {
            // Poisoned history lock: refuse through the rollback
            // tail below (finalize's rollback_error pattern). The
            // clear is all-or-nothing and runs before any tail
            // mutation, so the rollback leaves the outgoing
            // project's histories and stashes untouched.
            stage_ok = false;
        }
        if stage_ok {
            report(3, 3);
        }
        if stage_ok {
            // Convert the restored generation's native markers and
            // clear the format-absent chord table (see
            // restore_legacy_tables_after_load).
            self.restore_legacy_tables_after_load(
                &candidate.path.to_string_lossy(),
            );
            // Same reasoning as `load_project_with_outcome`: a restored ARUA
            // generation has no note fields, so any notes still scheduled are
            // the previously open project's. Rolling back below does not need
            // to restore them because nothing was cleared on failure.
            self.clear_midi_notes();
            // Legacy backup generations carry no editor-open flags:
            // clear the previous project's stash (mirroring legacy
            // load) so its slots cannot attach/stamp into the
            // restored project (round-25 D2), and bump the load
            // generation so the UI published-set resets.
            if let Ok(mut stash) = self.plugin_editor_open_stash.lock() {
                stash.clear();
            }
            if let Ok(mut pending) = self.plugin_editor_open_stash_pending.lock() {
                pending.clear();
            }
            self.bump_load_generation();
            let _ = std::fs::remove_file(&rollback_path);
            return Ok(());
        }
        let native_restored = engine.load_project(&rollback_path_text);
        let comping_restored = self.restore_comping_snapshot_json(&previous_comping);
        let midi_restored = self.set_midi_events_json(&previous_midi);
        let _ = std::fs::remove_file(&rollback_path);
        if project_load_rollback_complete(native_restored, comping_restored, midi_restored) {
            // Same reasoning as the legacy-load rollback tail: the
            // reload recreated the workers detached, so bump the load
            // generation to reset the UI published set and re-attach
            // the restored project's editors from their (never
            // cleared on this path) stash.
            self.bump_load_generation();
            if cancelled {
                Err(ProjectLoadFailure::Cancelled)
            } else {
                Err(ProjectLoadFailure::ProjectRejected)
            }
        } else {
            Err(ProjectLoadFailure::RollbackFailed)
        }
    }
}

#[cfg(test)]
mod project_transaction_lock_tests {
    use super::{lock_project_transaction_cancellable, ProjectTransactionLockFailure};

    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn temp_project_path(label: &str) -> String {
        let unique = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!(
                "hirari-{label}-{}-{unique}.hirari",
                std::process::id()
            ))
            .to_string_lossy()
            .into_owned()
    }

    fn poll_load_until_finished(core: &crate::HirariCore) -> anyhow::Result<()> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if let Some(result) = core.poll_project_load() {
                return result;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "load worker never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn poll_restore_until_finished(core: &crate::HirariCore) -> anyhow::Result<()> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if let Some(result) = core.poll_backup_restore() {
                return result;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "backup restore worker never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn cancellable_lock_wait_exits_on_cancel_without_acquiring() {
        let mutex = std::sync::Mutex::new(());
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let _held = mutex.lock().unwrap();
        let started = std::time::Instant::now();
        assert_eq!(
            lock_project_transaction_cancellable(&mutex, &cancel).map(|_| ()),
            Err(ProjectTransactionLockFailure::Cancelled),
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "a cancelled wait must exit promptly while the lock is held"
        );
        assert!(
            mutex.try_lock().is_err(),
            "the cancelled wait must not have acquired or displaced the holder"
        );
    }

    #[test]
    fn cancellable_lock_wait_acquires_after_release_when_not_cancelled() {
        let mutex = std::sync::Arc::new(std::sync::Mutex::new(()));
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let held = mutex.lock().unwrap();
        let waiter_mutex = mutex.clone();
        let acquired = std::thread::scope(|scope| {
            let waiter = scope.spawn(move || {
                lock_project_transaction_cancellable(&waiter_mutex, &cancel).map(|_| ())
            });
            std::thread::sleep(std::time::Duration::from_millis(20));
            assert!(
                !waiter.is_finished(),
                "an uncancelled waiter must keep waiting for the holder"
            );
            drop(held);
            waiter.join().unwrap()
        });
        assert_eq!(acquired, Ok(()));
    }

    #[test]
    fn cancellable_lock_wait_surfaces_poison_immediately() {
        let mutex = std::sync::Arc::new(std::sync::Mutex::new(()));
        let poison_mutex = mutex.clone();
        let panicked = std::thread::spawn(move || {
            let _held = poison_mutex.lock().unwrap();
            panic!("poison the project transaction lock for the helper test");
        })
        .join();
        assert!(panicked.is_err());
        let cancel = std::sync::atomic::AtomicBool::new(false);
        assert_eq!(
            lock_project_transaction_cancellable(&mutex, &cancel).map(|_| ()),
            Err(ProjectTransactionLockFailure::Poisoned),
        );
    }

    // The v2 load worker blocked on a held project-transaction lock
    // must exit with the cancellation as soon as the flag is set —
    // while the test thread still holds the lock — without hydrating.
    #[test]
    fn v2_load_cancelled_while_waiting_for_transaction_lock_never_hydrates() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        assert!(core.set_track_name(audio, "keep-me"));
        let path = temp_project_path("v2-lock-cancelled");
        assert!(core.save_project(&path));
        let before = core.get_project_layout_json();

        let held = core.project_transaction.lock().unwrap();
        core.start_project_load(&path)
            .expect("load worker must queue");
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(
            core.project_load_active(),
            "worker must be waiting on the held transaction lock"
        );
        assert!(core.cancel_project_load());
        let error = poll_load_until_finished(&core)
            .expect_err("a load cancelled while waiting must abort");
        assert!(
            error.to_string().contains("cancelled"),
            "the refusal must name the cancellation: {error}"
        );
        assert!(!core.project_load_active());
        drop(held);
        assert_eq!(
            core.get_project_layout_json(),
            before,
            "a load cancelled at the lock must not hydrate anything"
        );
        let _ = std::fs::remove_file(&path);
    }

    // The same contention without cancellation: the waiter acquires
    // after release, exactly like the old blocking lock, and the
    // load completes.
    #[test]
    fn v2_load_waits_for_transaction_lock_and_completes_after_release() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        assert!(core.set_track_name(audio, "keep-me"));
        let path = temp_project_path("v2-lock-contended");
        assert!(core.save_project(&path));
        let before = core.get_project_layout_json();

        let held = core.project_transaction.lock().unwrap();
        core.start_project_load(&path)
            .expect("load worker must queue");
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(
            core.project_load_active(),
            "worker must be waiting on the held transaction lock"
        );
        drop(held);
        poll_load_until_finished(&core).expect("contended load must complete after release");
        assert_eq!(core.get_project_layout_json(), before);
        let _ = std::fs::remove_file(&path);
    }

    // Legacy ARUA load through the worker: cancelled while blocked
    // on the held lock, it reports the exact cancellation string
    // and leaves the open project untouched.
    #[test]
    fn legacy_load_cancelled_while_waiting_for_transaction_lock_never_hydrates() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert!(core.set_midi_note_lyric(track, 67, 100, 0, 24_000, "other project"));
        let path = temp_project_path("legacy-lock-cancelled");
        assert!(core.save_project_legacy_native(&path));
        let before = core.get_project_layout_json();

        let held = core.project_transaction.lock().unwrap();
        core.start_project_load(&path)
            .expect("load worker must queue");
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(
            core.project_load_active(),
            "worker must be waiting on the held transaction lock"
        );
        assert!(core.cancel_project_load());
        let error = poll_load_until_finished(&core)
            .expect_err("a load cancelled while waiting must abort");
        assert!(
            error.to_string().contains("project load cancelled"),
            "the refusal must name the cancellation: {error}"
        );
        assert!(!core.project_load_active());
        drop(held);
        assert_eq!(core.get_project_layout_json(), before);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{path}.comping.json"));
        let _ = std::fs::remove_file(format!("{path}.midi-events.json"));
    }

    // ARUA backup restore through its worker: cancelled while
    // blocked on the held lock, it reports the restore-cancellation
    // string and leaves the open project untouched.
    #[test]
    fn backup_restore_cancelled_while_waiting_for_transaction_lock_never_hydrates() {
        let _guard = crate::tests::native_engine_test_guard();
        let path = temp_project_path("restore-lock-cancelled");
        let before_restore = format!("{path}.before-restore");
        let _ = std::fs::remove_file(&before_restore);
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert!(core.set_midi_note_lyric(track, 74, 100, 0, 24_000, "backup note"));
        assert!(core.save_project_legacy_native(&path));
        // Second save rotates the first into `.bak.1`.
        assert!(core.save_project_legacy_native(&path));
        assert!(std::path::Path::new(&format!("{path}.bak.1")).is_file());
        assert!(core.set_midi_note_lyric(track, 67, 100, 0, 24_000, "other project"));
        let before = core.get_project_layout_json();

        let held = core.project_transaction.lock().unwrap();
        core.start_project_backup_restore(&path, 1)
            .expect("restore worker must queue");
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(
            core.backup_restore_active(),
            "worker must be waiting on the held transaction lock"
        );
        assert!(core.cancel_backup_restore());
        let error = poll_restore_until_finished(&core)
            .expect_err("a restore cancelled while waiting must abort");
        assert!(
            error.to_string().contains("backup restore cancelled"),
            "the refusal must name the cancellation: {error}"
        );
        assert!(!core.backup_restore_active());
        drop(held);
        assert_eq!(core.get_project_layout_json(), before);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{path}.bak.1"));
        let _ = std::fs::remove_file(&before_restore);
        let _ = std::fs::remove_file(format!("{path}.comping.json"));
        let _ = std::fs::remove_file(format!("{path}.midi-events.json"));
    }
}

// Round-28 P2-1: a failed load that rolls back reloads the native
// snapshot, recreating the sandbox workers detached from their
// editors. The restored content is identical to the pre-load
// project, so without a load-generation bump the editor-open
// envelope (keyed into the UI published set) would still mark the
// slots done and the editors would never re-attach. Failures that
// return before any snapshot/reload must not bump.
#[cfg(test)]
mod project_load_rollback_generation_tests {
    use super::ProjectLoadFailure;

    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn temp_project_path(label: &str) -> String {
        let unique = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!(
                "hirari-{label}-{}-{unique}.hirari",
                std::process::id()
            ))
            .to_string_lossy()
            .into_owned()
    }

    fn envelope_generation(core: &crate::HirariCore) -> u64 {
        let envelope: serde_json::Value =
            serde_json::from_str(&core.plugin_editor_open_slots_json())
                .expect("editor-open envelope parses");
        envelope["load_generation"]
            .as_u64()
            .expect("envelope carries load_generation")
    }

    fn seed_editor_stash(core: &crate::HirariCore, track: u32) {
        core.plugin_editor_open_stash
            .lock()
            .unwrap()
            .insert(
                (track, 0),
                crate::project_contracts::PluginEditorOpenIdentity {
                    plugin_id: "rollback-probe-plugin".to_owned(),
                    binary_hash: String::new(),
                },
            );
    }

    fn editor_stash_contains(core: &crate::HirariCore, track: u32) -> bool {
        core.plugin_editor_open_stash
            .lock()
            .unwrap()
            .contains_key(&(track, 0))
    }

    // Mid-hydration failure (cancelled at finalize, after the
    // rollback snapshot was taken and the candidate graph built):
    // the v2 rollback reload must advance the load generation so
    // the envelope differs, while the active editor stash survives
    // untouched (only the pending set was seeded, never committed).
    #[test]
    fn v2_failed_load_rollback_advances_load_generation_and_preserves_stash() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        assert!(core.set_track_name(first, "keep-first"));
        assert!(core.set_track_name(second, "keep-second"));
        let path = temp_project_path("v2-rollback-generation");
        // Seed a real editor-open slot (missing-plugin placeholder,
        // mirroring the roundtrip editor-open fixtures) and load it
        // once so the active stash carries a matching identity: a
        // hand-inserted entry for a nonexistent slot would be
        // legitimately pruned by the save-time stamp inside the
        // rollback capture's document build.
        let mut document = core
            .project_document_snapshot_v2("candidate", core.get_tempo())
            .expect("project document snapshot must succeed");
        let schema = crate::project::PLUGIN_STATE_SCHEMA_VERSION;
        let track = document
            .tracks
            .iter_mut()
            .find(|track| track.id == first)
            .expect("the first audio track must be in the document");
        track.plugin_types = vec![u32::MAX];
        track.plugin_bypasses = vec![false];
        track.plugin_parameter_values = vec![Vec::new()];
        track.plugin_states = vec![Vec::new()];
        track.plugin_gui_states = vec![Vec::new()];
        track.plugin_state_versions = vec![schema];
        track.sandbox_plugin_paths = vec!["/nonexistent-hirari/RollbackProbePlugin.vst3".to_owned()];
        track.sandbox_plugin_states = vec![Vec::new()];
        track.sandbox_plugin_state_versions = vec![schema];
        document
            .plugin_instances
            .retain(|instance| instance.track_id != first);
        document
            .plugin_instances
            .push(crate::project_contracts::PluginInstanceContract {
                instance_id: format!("track:{first}:slot:0"),
                track_id: first,
                slot_index: 0,
                format: crate::project_contracts::PluginFormat::Vst3,
                bundle_path: "/nonexistent-hirari/RollbackProbePlugin.vst3".to_owned(),
                plugin_id: "rollback-probe-plugin".to_owned(),
                bus_layout: Vec::new(),
                output_buses: Vec::new(),
                component_ids: Vec::new(),
                input_channels: 0,
                output_channels: 2,
                sidechain_channels: 0,
                parameter_ids: Vec::new(),
                parameter_values: Vec::new(),
                latency_samples: 0,
                state_blob: Vec::new(),
                gui_state: Vec::new(),
                editor_open: true,
                bypassed: false,
                offline: false,
                quarantined: false,
                binary_hash: "cd".repeat(32),
                capability: "sandbox".to_owned(),
                vendor: None,
                plugin_version: String::new(),
                architecture: std::env::consts::ARCH.to_owned(),
                state_schema_version: schema,
                state_generation: 0,
                kind: None,
            });
        document.save_atomic(&path).unwrap();
        core.load_project_v2(&path)
            .expect("editor-open project must load");
        let mut open_slots: serde_json::Value = serde_json::Value::Null;
        for _ in 0..200 {
            open_slots =
                serde_json::from_str(&core.plugin_editor_open_slots_json()).expect("envelope");
            if open_slots["slots"]
                .as_array()
                .is_some_and(|slots| !slots.is_empty())
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let native_track = open_slots["slots"][0][0]
            .as_u64()
            .expect("seeded slot must publish after load") as u32;
        assert!(
            editor_stash_contains(&core, native_track),
            "the successful load must commit the editor stash: {open_slots}"
        );
        let before_generation = core.load_generation();
        let before_envelope = core.plugin_editor_open_slots_json();
        assert_eq!(envelope_generation(&core), before_generation);
        let before_layout = core.get_project_layout_json();

        // Cancel on the last progress unit before finalize: the
        // snapshot exists and candidate tracks were recreated, so
        // the failure flows through the native rollback reload.
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let error = core
            .load_project_v2_cancellable_with_progress(
                &path,
                &cancel,
                &|done, total| {
                    if done + 1 == total {
                        cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                },
            )
            .expect_err("a load cancelled at finalize must abort");
        assert!(
            error.to_string().contains("cancelled"),
            "the refusal must name the cancellation: {error:#}"
        );
        assert_eq!(
            core.load_generation(),
            before_generation + 1,
            "the rollback reload must bump the load generation exactly once"
        );
        assert_eq!(envelope_generation(&core), core.load_generation());
        assert_ne!(
            core.plugin_editor_open_slots_json(),
            before_envelope,
            "the re-attachable envelope must differ from the pre-load one"
        );
        assert!(
            editor_stash_contains(&core, native_track),
            "rollback must preserve the outgoing project's editor stash"
        );
        let after_envelope: serde_json::Value =
            serde_json::from_str(&core.plugin_editor_open_slots_json()).expect("envelope");
        assert_eq!(
            after_envelope["slots"],
            serde_json::json!([[native_track, 0]]),
            "the restored slot must be re-attachable from the envelope: {after_envelope}"
        );
        assert_eq!(
            core.get_project_layout_json(),
            before_layout,
            "rollback must restore the previous project"
        );
        let _ = std::fs::remove_file(&path);
    }

    // Early failures (unparseable document, missing file, malformed
    // legacy sidecar) return before any snapshot or worker
    // recreation: no bump, or every refused open would storm a
    // needless re-attach.
    #[test]
    fn early_load_failures_do_not_advance_load_generation() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "keep-me"));
        let before_generation = core.load_generation();
        let before_envelope = core.plugin_editor_open_slots_json();
        let before_layout = core.get_project_layout_json();

        let garbage_path = temp_project_path("early-garbage");
        std::fs::write(&garbage_path, "{ not a project").unwrap();
        assert!(
            core.load_project_v2(&garbage_path).is_err(),
            "an unparseable document must be refused"
        );
        assert_eq!(core.load_generation(), before_generation);

        let missing_path = temp_project_path("early-missing");
        assert_eq!(
            core.load_project_with_outcome_cancellable(
                &missing_path,
                &std::sync::atomic::AtomicBool::new(false),
            ),
            Err(ProjectLoadFailure::ProjectNotFound)
        );
        assert_eq!(core.load_generation(), before_generation);

        // A malformed legacy sidecar is rejected by pre-validation,
        // before the rollback checkpoint is taken.
        let legacy_path = temp_project_path("early-legacy-sidecar");
        assert!(core.save_project_legacy_native(&legacy_path));
        std::fs::write(format!("{legacy_path}.midi-events.json"), "{broken").unwrap();
        assert_eq!(
            core.load_project_with_outcome_cancellable(
                &legacy_path,
                &std::sync::atomic::AtomicBool::new(false),
            ),
            Err(ProjectLoadFailure::ProjectRejected)
        );
        assert_eq!(
            core.load_generation(),
            before_generation,
            "early failures must not bump the load generation"
        );
        assert_eq!(core.plugin_editor_open_slots_json(), before_envelope);
        assert_eq!(core.get_project_layout_json(), before_layout);
        let _ = std::fs::remove_file(&garbage_path);
        let _ = std::fs::remove_file(&legacy_path);
        let _ = std::fs::remove_file(format!("{legacy_path}.comping.json"));
        let _ = std::fs::remove_file(format!("{legacy_path}.midi-events.json"));
    }

    // Legacy failure after the native graph loaded (midi sidecar
    // parses as JSON but not as events): the rollback tail reloads
    // the checkpoint, so the generation must advance. The editor
    // and GUI stashes survive because the legacy clear runs only
    // on the success path.
    #[test]
    fn legacy_failed_load_rollback_advances_generation_and_preserves_stashes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        assert!(core.set_midi_note_lyric(track, 67, 100, 0, 24_000, "keep lyric"));
        let path = temp_project_path("legacy-rollback-generation");
        assert!(core.save_project_legacy_native(&path));
        seed_editor_stash(&core, track);
        core.plugin_gui_state_stash
            .lock()
            .unwrap()
            .insert((track, 0), vec![1, 2, 3]);
        let before_generation = core.load_generation();
        let before_layout = core.get_project_layout_json();

        std::fs::write(format!("{path}.midi-events.json"), "{\"bogus\":true}").unwrap();
        assert_eq!(
            core.load_project_with_outcome_cancellable(
                &path,
                &std::sync::atomic::AtomicBool::new(false),
            ),
            Err(ProjectLoadFailure::ProjectRejected)
        );
        assert_eq!(
            core.load_generation(),
            before_generation + 1,
            "the legacy rollback reload must bump the load generation exactly once"
        );
        assert_eq!(envelope_generation(&core), core.load_generation());
        assert!(
            editor_stash_contains(&core, track),
            "rollback must preserve the editor-open stash"
        );
        assert_eq!(
            core.plugin_gui_state_stash.lock().unwrap().get(&(track, 0)),
            Some(&vec![1, 2, 3]),
            "rollback must preserve the GUI-state stash"
        );
        assert_eq!(core.get_project_layout_json(), before_layout);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{path}.comping.json"));
        let _ = std::fs::remove_file(format!("{path}.midi-events.json"));
    }

    // Backup restore failing at the comping stage (valid JSON,
    // wrong shape) flows through the same rollback tail: the
    // generation must advance and the editor stash survive.
    #[test]
    fn backup_failed_restore_rollback_advances_generation_and_preserves_stash() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        assert!(core.set_midi_note_lyric(track, 74, 100, 0, 24_000, "backup lyric"));
        let path = temp_project_path("backup-rollback-generation");
        let before_restore = format!("{path}.before-restore");
        let _ = std::fs::remove_file(&before_restore);
        assert!(core.save_project_legacy_native(&path));
        assert!(core.save_project_legacy_native(&path));
        assert!(std::path::Path::new(&format!("{path}.bak.1")).is_file());
        seed_editor_stash(&core, track);
        let before_generation = core.load_generation();
        let before_layout = core.get_project_layout_json();

        std::fs::write(
            format!("{path}.comping.json.bak.1"),
            "{\"takes\":\"bogus\",\"current_comp\":[]}",
        )
        .unwrap();
        assert_eq!(
            core.restore_project_backup_cancellable(
                &path,
                1,
                &std::sync::atomic::AtomicBool::new(false),
            ),
            Err(ProjectLoadFailure::ProjectRejected)
        );
        assert_eq!(
            core.load_generation(),
            before_generation + 1,
            "the backup rollback reload must bump the load generation exactly once"
        );
        assert_eq!(envelope_generation(&core), core.load_generation());
        assert!(
            editor_stash_contains(&core, track),
            "rollback must preserve the editor-open stash"
        );
        assert_eq!(core.get_project_layout_json(), before_layout);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{path}.bak.1"));
        let _ = std::fs::remove_file(&before_restore);
        let _ = std::fs::remove_file(format!("{path}.comping.json"));
        let _ = std::fs::remove_file(format!("{path}.midi-events.json"));
        let _ = std::fs::remove_file(format!("{path}.comping.json.bak.1"));
        let _ = std::fs::remove_file(format!("{path}.midi-events.json.bak.1"));
    }
}

// Round-34 P2-2 residual: the legacy-load and ARUA backup-restore
// success tails clear the marker/chord histories (mirroring the v2
// finalize tail), so an entry recorded against the previous
// project's tables cannot pop at native depth 0 and install the
// stale table into the loaded project. Failed loads/restores
// preserve the outgoing histories and tables: the tails never touch
// them and the clears run only on the success path (a poisoned
// clear refuses into the same rollback tail). The tables themselves
// are NOT restored on legacy success — the ARUA container carries
// no Rust marker/chord table (see
// `clear_marker_chord_comping_histories`), so they keep their pre-load
// contents; that residual gap is pinned here deliberately rather
// than papered over with invented document fields.
#[cfg(test)]
mod legacy_backup_marker_chord_history_tests {
    use super::ProjectLoadFailure;

    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn temp_project_path(label: &str) -> String {
        let unique = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!(
                "hirari-{label}-{}-{unique}.hirari",
                std::process::id()
            ))
            .to_string_lossy()
            .into_owned()
    }

    fn no_cancel() -> std::sync::atomic::AtomicBool {
        std::sync::atomic::AtomicBool::new(false)
    }

    #[allow(clippy::type_complexity)]
    fn history_lens(
        core: &crate::HirariCore,
    ) -> (usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize)
    {
        (
            core.marker_history.lock().unwrap().len(),
            core.marker_redo_history.lock().unwrap().len(),
            core.chord_history.lock().unwrap().len(),
            core.chord_redo_history.lock().unwrap().len(),
            core.comping_history.lock().unwrap().len(),
            core.comping_redo_history.lock().unwrap().len(),
            core.key_event_history.lock().unwrap().len(),
            core.key_event_redo_history.lock().unwrap().len(),
            core.repeat_section_history.lock().unwrap().len(),
            core.repeat_section_redo_history.lock().unwrap().len(),
            core.drum_lane_history.lock().unwrap().len(),
            core.drum_lane_redo_history.lock().unwrap().len(),
        )
    }

    fn assert_histories_seeded(core: &crate::HirariCore) {
        let (
            markers,
            marker_redos,
            chords,
            chord_redos,
            compings,
            comping_redos,
            keys,
            key_redos,
            repeats,
            repeat_redos,
            drums,
            drum_redos,
        ) = history_lens(core);
        assert!(
            markers > 0
                && marker_redos > 0
                && chords > 0
                && chord_redos > 0
                && compings > 0
                && comping_redos > 0
                && keys > 0
                && key_redos > 0
                && repeats > 0
                && repeat_redos > 0
                && drums > 0
                && drum_redos > 0,
            "seed must leave every marker/chord/comping/key/repeat/drum history and \
             redo stack non-empty: markers={markers} marker_redos={marker_redos} \
             chords={chords} chord_redos={chord_redos} compings={compings} \
             comping_redos={comping_redos} keys={keys} key_redos={key_redos} \
             repeats={repeats} repeat_redos={repeat_redos} drums={drums} \
             drum_redos={drum_redos}"
        );
    }

    fn assert_histories_cleared(core: &crate::HirariCore) {
        assert_eq!(
            history_lens(core),
            (0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0),
            "a successful legacy load/restore must clear marker+chord+comping+key+repeat+drum history and redo stacks"
        );
    }

    /// Records marker and chord history entries (and redo clones) —
    /// the project-A side of the audit trigger: drag a marker/chord,
    /// switch project, press Undo at native depth 0.
    fn seed_marker_and_chord_histories(core: &crate::HirariCore) {
        assert!(core.upsert_marker(7, "Chorus", 4.0, "#646496"));
        assert!(core.move_marker(7, 8.0, None));
        assert!(core.move_marker(7, 12.0, None));
        assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
        assert!(core.move_chord_event(0, 480));
        assert!(core.move_chord_event(480, 960));
        let marker_entry = core
            .marker_history
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        core.marker_redo_history
            .lock()
            .unwrap()
            .push(marker_entry);
        let chord_entry = core.chord_history.lock().unwrap().last().unwrap().clone();
        core.chord_redo_history.lock().unwrap().push(chord_entry);
        assert!(core.set_key_signature_event(4.0, 2, false));
        assert!(core.upsert_repeat_section(1, 0.0, 8.0));
        assert!(core.set_drum_lane_name(36, "Custom Kick"));
        let key_entry = core
            .key_event_history
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        core.key_event_redo_history.lock().unwrap().push(key_entry);
        let repeat_entry = core
            .repeat_section_history
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        core.repeat_section_redo_history
            .lock()
            .unwrap()
            .push(repeat_entry);
        let drum_entry = core
            .drum_lane_history
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        core.drum_lane_redo_history.lock().unwrap().push(drum_entry);
        // Synthetic comping entry (default orchestrator both sides):
        // enough to prove the stack is seeded/cleared/preserved; the
        // entry shape matches CompingHistoryEntry exactly.
        let comping_entry = crate::CompingHistoryEntry {
            before: crate::comping::CompingOrchestrator::default(),
            after: crate::comping::CompingOrchestrator::default(),
            native_undo_depth: Some(0),
        };
        core.comping_history.lock().unwrap().push(comping_entry.clone());
        core.comping_redo_history.lock().unwrap().push(comping_entry);
        assert_histories_seeded(core);
    }

    fn cleanup(path: &str) {
        for candidate in [
            path.to_owned(),
            format!("{path}.bak.1"),
            format!("{path}.before-restore"),
            format!("{path}.comping.json"),
            format!("{path}.midi-events.json"),
            format!("{path}.comping.json.bak.1"),
            format!("{path}.midi-events.json.bak.1"),
        ] {
            let _ = std::fs::remove_file(candidate);
        }
    }

    #[test]
    fn legacy_load_success_clears_marker_and_chord_histories() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        seed_marker_and_chord_histories(&core);
        let path = temp_project_path("legacy-marker-chord-history");
        assert!(core.save_project_legacy_native(&path));
        assert_histories_seeded(&core);

        assert_eq!(
            core.load_project_with_outcome_cancellable(&path, &no_cancel()),
            Ok(())
        );
        assert_histories_cleared(&core);

        // The audit trigger: Undo at native depth 0 must not pop a
        // stale entry and install project A's table into B. (The
        // tables keep their pre-load contents — the documented
        // legacy table gap — but Undo must not move them.)
        let markers = core.markers_json();
        let chords = core.chord_track_json();
        let comping = core.comping_snapshot_json();
        let keys = core.key_signature_events_json();
        let repeats = core.repeat_sections_json();
        let drums = core.drum_lane_names_json();
        core.undo();
        assert_eq!(core.markers_json(), markers);
        assert_eq!(core.chord_track_json(), chords);
        assert_eq!(
            core.comping_snapshot_json(),
            comping,
            "undo at native depth 0 must not install a stale comping snapshot"
        );
        assert_eq!(core.key_signature_events_json(), keys);
        assert_eq!(core.repeat_sections_json(), repeats);
        assert_eq!(core.drum_lane_names_json(), drums);
        cleanup(&path);
    }

    #[test]
    fn backup_restore_success_clears_marker_and_chord_histories() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        seed_marker_and_chord_histories(&core);
        let path = temp_project_path("backup-marker-chord-history");
        let before_restore = format!("{path}.before-restore");
        let _ = std::fs::remove_file(&before_restore);
        assert!(core.save_project_legacy_native(&path));
        // Second save rotates the first into `.bak.1`.
        assert!(core.save_project_legacy_native(&path));
        assert!(std::path::Path::new(&format!("{path}.bak.1")).is_file());
        assert_histories_seeded(&core);

        assert_eq!(
            core.restore_project_backup_cancellable(&path, 1, &no_cancel()),
            Ok(())
        );
        assert_histories_cleared(&core);

        let markers = core.markers_json();
        let chords = core.chord_track_json();
        let comping = core.comping_snapshot_json();
        let keys = core.key_signature_events_json();
        let repeats = core.repeat_sections_json();
        let drums = core.drum_lane_names_json();
        core.undo();
        assert_eq!(core.markers_json(), markers);
        assert_eq!(core.chord_track_json(), chords);
        assert_eq!(
            core.comping_snapshot_json(),
            comping,
            "undo at native depth 0 must not install a stale comping snapshot"
        );
        assert_eq!(core.key_signature_events_json(), keys);
        assert_eq!(core.repeat_sections_json(), repeats);
        assert_eq!(core.drum_lane_names_json(), drums);
        cleanup(&path);
    }

    // Mid-hydration failure (midi sidecar parses as JSON but not as
    // events): the rollback tail reloads the checkpoint. The
    // outgoing project's histories and tables must survive intact —
    // and still replay, since that project is still the open one.
    #[test]
    fn legacy_failed_load_preserves_marker_and_chord_histories_and_tables() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        seed_marker_and_chord_histories(&core);
        let lens_before = history_lens(&core);
        let markers_before = core.markers_json();
        let chords_before = core.chord_track_json();
        let path = temp_project_path("legacy-failed-marker-chord-history");
        assert!(core.save_project_legacy_native(&path));

        std::fs::write(format!("{path}.midi-events.json"), "{\"bogus\":true}").unwrap();
        assert_eq!(
            core.load_project_with_outcome_cancellable(&path, &no_cancel()),
            Err(ProjectLoadFailure::ProjectRejected)
        );
        assert_eq!(
            history_lens(&core),
            lens_before,
            "a failed legacy load must preserve the outgoing marker/chord histories"
        );
        assert_eq!(core.markers_json(), markers_before);
        assert_eq!(core.chord_track_json(), chords_before);

        // Preservation is functional, not just structural: the
        // still-open project's own undo entries replay.
        core.undo();
        assert_ne!(core.markers_json(), markers_before);
        assert_ne!(core.chord_track_json(), chords_before);
        cleanup(&path);
    }

    // Backup restore failing at the comping stage (valid JSON,
    // wrong shape) flows through the same rollback tail: histories
    // and tables must survive.
    #[test]
    fn backup_failed_restore_preserves_marker_and_chord_histories_and_tables() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        seed_marker_and_chord_histories(&core);
        let lens_before = history_lens(&core);
        let markers_before = core.markers_json();
        let chords_before = core.chord_track_json();
        let path = temp_project_path("backup-failed-marker-chord-history");
        let before_restore = format!("{path}.before-restore");
        let _ = std::fs::remove_file(&before_restore);
        assert!(core.save_project_legacy_native(&path));
        assert!(core.save_project_legacy_native(&path));
        assert!(std::path::Path::new(&format!("{path}.bak.1")).is_file());

        std::fs::write(
            format!("{path}.comping.json.bak.1"),
            "{\"takes\":\"bogus\",\"current_comp\":[]}",
        )
        .unwrap();
        assert_eq!(
            core.restore_project_backup_cancellable(&path, 1, &no_cancel()),
            Err(ProjectLoadFailure::ProjectRejected)
        );
        assert_eq!(
            history_lens(&core),
            lens_before,
            "a failed backup restore must preserve the outgoing marker/chord histories"
        );
        assert_eq!(core.markers_json(), markers_before);
        assert_eq!(core.chord_track_json(), chords_before);
        cleanup(&path);
    }

    #[test]
    fn legacy_load_converts_native_markers_clears_chords_and_save_syncs_edits() {
        // Round-36: ARUA tail markers convert into the Rust table on
        // legacy load (sequential ids, tempo-mapped beats, low-24-bit
        // colors), the format-absent chord table clears instead of
        // carrying the previous project's chords, and Rust marker
        // edits sync back into the arrangement document on legacy
        // save so they round-trip.
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.upsert_marker(7, "Chorus", 4.0, "#a1b2c3"));
        assert!(core.upsert_marker(8, "Verse", 20.0, "#445566"));
        assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
        let path = temp_project_path("legacy-marker-conversion");
        assert!(core.save_project_legacy_native(&path));

        // Fresh project carrying ONLY a wrong chord; its markers are
        // reset by new_project, the chord is not (seeded after it).
        core.new_project();
        assert!(core.add_chord_event(0, 62, vec![0, 3, 7], "Dm"));
        assert_eq!(
            core.load_project_with_outcome_cancellable(&path, &no_cancel()),
            Ok(())
        );

        let markers: serde_json::Value = serde_json::from_str(&core.markers_json()).unwrap();
        let markers = markers.as_array().expect("markers array");
        // The core seeds START/DEVELOPMENT defaults into the Rust
        // table at init, so the synced file carries those two plus
        // the seeded Chorus/Verse; conversion renumbers sequentially
        // in sample order.
        let by_label = |label: &str| {
            markers
                .iter()
                .find(|m| m["label"] == label)
                .unwrap_or_else(|| panic!("marker {label} missing: {markers:?}"))
        };
        assert_eq!(markers.len(), 4, "converted markers: {markers:?}");
        let chorus = by_label("Chorus");
        assert_eq!(chorus["color"], "#a1b2c3");
        assert!(
            (chorus["beat"].as_f64().unwrap() - 4.0).abs() < 0.01,
            "chorus beat: {}",
            chorus["beat"]
        );
        assert!(
            chorus.get("end_beat").is_none(),
            "native markers are points: {chorus}"
        );
        let verse = by_label("Verse");
        assert_eq!(verse["color"], "#445566");
        assert!(
            (verse["beat"].as_f64().unwrap() - 20.0).abs() < 0.01,
            "verse beat: {}",
            verse["beat"]
        );
        let chorus_id = chorus["id"].as_u64().unwrap() as u32;
        assert_eq!(by_label("START")["beat"], 0.0);
        assert_eq!(by_label("DEVELOPMENT")["beat"], 32.0);
        assert_eq!(
            core.chord_track_json(),
            "[]",
            "ARUA carries no chords: previous project's Dm must not survive the load"
        );

        // Edit in Rust, save legacy again (sync must carry the edit
        // into the arrangement document), reload into a fresh reset.
        assert!(core.move_marker(chorus_id, 6.0, None));
        assert!(core.save_project_legacy_native(&path));
        core.new_project();
        assert_eq!(
            core.load_project_with_outcome_cancellable(&path, &no_cancel()),
            Ok(())
        );
        let markers: serde_json::Value = serde_json::from_str(&core.markers_json()).unwrap();
        let chorus = markers
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["label"] == "Chorus")
            .expect("chorus marker survives the synced save");
        assert!(
            (chorus["beat"].as_f64().unwrap() - 6.0).abs() < 0.01,
            "synced edit must round-trip, beat: {}",
            chorus["beat"]
        );
        cleanup(&path);
    }
}
