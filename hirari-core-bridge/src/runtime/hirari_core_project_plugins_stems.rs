//! Stems-batch workflow for HirariCore, split out of hirari_core_project_plugins.rs.
use super::*;

/// Shared stereo decode for the offline separation paths
/// (batches 554/556): mono duplicates to dual-mono, more
/// than 2 channels and invalid rates are refused.
fn decode_stereo_for_separation(input_path: &str) -> Result<(Vec<f32>, u32), String> {
    let (samples, sample_rate_f64, channels, _bits) =
        crate::preview_audio_runtime::decode_wav(std::path::Path::new(input_path))?;
    if channels == 0 || channels > 2 {
        return Err(format!(
            "separation needs mono or stereo input, got {channels} channels"
        ));
    }
    // Match the shared range the WAV writers below admit, so an
    // out-of-range input fails here instead of after separation.
    if !crate::dsp_limits::is_supported_sample_rate(sample_rate_f64) {
        return Err("separation: sample rate is outside the supported range".to_owned());
    }
    let sample_rate = sample_rate_f64.round() as u32;
    let stereo: Vec<f32> = if channels == 1 {
        samples.iter().flat_map(|s| [*s, *s]).collect()
    } else {
        samples
    };
    Ok((stereo, sample_rate))
}

impl HirariCore {
    /// Phase 1 of a stems export: validate the whole batch, derive every
    /// destination through the one shared naming policy, and park the queue
    /// on the core.
    ///
    /// Returns `{"ok":true,"total":N,"format":F}` on success, or the same bare
    /// error document `hirari render stems` has always emitted — the codes and
    /// messages are unchanged on purpose, they are the CLI's contract.
    ///
    /// The control-plane transaction is held only while the layout is
    /// snapshotted, not across the renders that follow. A render never mutates
    /// the project, and each surface is already serialized against save and
    /// load for the whole batch: the CLI is single threaded, and the GUI's
    /// single-slot operation gate refuses Save/Load/Recover while its Render
    /// lease is held (its autosave additionally requires `!is_rendering`).
    /// Holding this mutex for the length of a multi-minute render would only
    /// stall `save_project_with_optional_ui_midi_notes`, which shares it.
    pub fn stem_batch_prepare(
        &self,
        output_dir: &str,
        format: u32,
        requested_track_ids: &[u32],
        tail_seconds: f32,
        pre_fader: bool,
        include_inserts: bool,
    ) -> String {
        self.stem_batch_prepare_range(
            output_dir,
            format,
            requested_track_ids,
            tail_seconds,
            pre_fader,
            include_inserts,
            None,
        )
    }

    /// [`Self::stem_batch_prepare`] with an optional offline render window
    /// `[start, end)` in samples applied to every stem: each stem file then
    /// covers exactly the window (no tail appended), starting its offline
    /// playhead at `start`. Used by Render in Place's cycle-range mode.
    pub fn stem_batch_prepare_range(
        &self,
        output_dir: &str,
        format: u32,
        requested_track_ids: &[u32],
        tail_seconds: f32,
        pre_fader: bool,
        include_inserts: bool,
        range: Option<std::ops::Range<u64>>,
    ) -> String {
        if format > 3 || !tail_seconds.is_finite() || !(0.0..=60.0).contains(&tail_seconds) {
            return "{\"code\":\"unsupported_render_format\",\"retryable\":false}".to_owned();
        }
        if range.as_ref().is_some_and(|span| span.is_empty()) {
            return "{\"code\":\"invalid_stem_range\",\"retryable\":false}".to_owned();
        }
        let output_dir_path = std::path::Path::new(output_dir);
        if !output_dir_path.is_dir() {
            return "{\"code\":\"invalid_stem_output_directory\",\"retryable\":false}".to_owned();
        }
        if self.recording_preview_active() {
            return "{\"code\":\"recording_active\",\"retryable\":true}".to_owned();
        }
        let Ok(_transaction) = self.project_transaction.lock() else {
            return "{\"code\":\"project_transaction_busy\",\"retryable\":true}".to_owned();
        };
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let layout: serde_json::Value =
            match serde_json::from_str(engine.project_layout_json().as_str()) {
                Ok(layout) => layout,
                Err(_) => {
                    return "{\"code\":\"invalid_project_snapshot\",\"retryable\":false}"
                        .to_owned()
                }
            };
        let Some(tracks) = layout.as_array() else {
            return "{\"code\":\"invalid_project_snapshot\",\"retryable\":false}".to_owned();
        };
        if tracks.is_empty() {
            return "{\"code\":\"no_tracks_for_stem_export\",\"retryable\":false}".to_owned();
        }

        let requested: std::collections::HashSet<u32> =
            requested_track_ids.iter().copied().collect();
        if requested.len() != requested_track_ids.len() || requested.iter().any(|id| *id == 0) {
            return "{\"code\":\"invalid_stem_track_selection\",\"retryable\":false}".to_owned();
        }
        let selected_tracks: Vec<&serde_json::Value> = if requested.is_empty() {
            tracks.iter().collect()
        } else {
            tracks
                .iter()
                .filter(|track| {
                    track
                        .get("id")
                        .and_then(serde_json::Value::as_u64)
                        .is_some_and(|id| requested.contains(&(id as u32)))
                })
                .collect()
        };
        if !requested.is_empty() && selected_tracks.len() != requested.len() {
            return serde_json::json!({
                "code": "stem_track_not_found",
                "retryable": false,
                "requested_track_ids": requested_track_ids,
            })
            .to_string();
        }

        let mut planned = Vec::with_capacity(selected_tracks.len());
        let mut names = std::collections::HashSet::with_capacity(tracks.len());
        for track in selected_tracks {
            let Some(track_id) = track
                .get("id")
                .and_then(serde_json::Value::as_u64)
                .map(|id| id as u32)
            else {
                return "{\"code\":\"invalid_track_id\",\"retryable\":false}".to_owned();
            };
            let raw_name = track
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("track");
            let name = crate::stem_export::safe_stem_name(raw_name, track_id, &mut names);
            planned.push((track_id, output_dir_path.join(format!("{name}.wav"))));
        }

        // Reject the whole batch before changing any render-only solo state.
        // Otherwise a pre-existing second stem would cause the first stem to
        // render and then be deleted during rollback, making a dry-run look
        // destructive and needlessly exercising the audio graph.
        if let Some((_, existing)) = planned
            .iter()
            .find(|(_, path)| std::fs::symlink_metadata(path).is_ok())
        {
            return serde_json::json!({
                "code": "stem_output_exists",
                "path": existing,
                "retryable": false,
                "restored_render_target": true,
            })
            .to_string();
        }

        let mut parked = self
            .stem_batch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if parked.is_some() {
            return r#"{"code":"stem_batch_busy","retryable":true}"#.to_owned();
        }
        let mut batch = crate::stem_export::StemBatchState::new(
            planned,
            format,
            (Self::bounded_render_tail_seconds(tail_seconds) * 1000.0) as u32,
            pre_fader,
            include_inserts,
        );
        // Validated above, so this cannot refuse; keep the refusal honest
        // instead of parking a batch parked with a silently dropped range.
        if !batch.set_range(range) {
            return "{\"code\":\"invalid_stem_range\",\"retryable\":false}".to_owned();
        }
        let total = batch.progress().1;
        *parked = Some(batch);
        serde_json::json!({"ok": true, "total": total, "format": format}).to_string()
    }

    /// Phase 2: report the next stem. A finished batch returns its outputs
    /// and is cleared from the core.
    pub fn stem_batch_next(&self) -> String {
        let mut parked = self
            .stem_batch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(batch) = parked.as_mut() else {
            return "{\"code\":\"stem_batch_not_started\",\"retryable\":false}".to_owned();
        };
        if batch.is_complete() {
            let (outputs, format) = (batch.outputs(), batch.format());
            *parked = None;
            return serde_json::json!({
                "ok": true,
                "state": "complete",
                "outputs": outputs,
                "format": format,
            })
            .to_string();
        }
        let (track_id, path) = match batch.next_target() {
            Some(target) => target,
            None => {
                *parked = None;
                return "{\"code\":\"stem_batch_not_started\",\"retryable\":false}".to_owned();
            }
        };
        let (rendered, total) = batch.progress();
        serde_json::json!({
            "ok": true,
            "state": "ready",
            "index": rendered,
            "total": total,
            "format": batch.format(),
            "track_id": track_id,
            "output": path.to_string_lossy(),
        })
        .to_string()
    }

    /// Starts the next stem on the bounce worker with the batch's settings.
    pub fn start_stem_render_async_to(&self, output: &str, format: u32) -> bool {
        self.render_next_stem(output, format, true)
    }

    fn render_next_stem(&self, output: &str, format: u32, asynchronous: bool) -> bool {
        let parked = self
            .stem_batch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(batch) = parked.as_ref() else {
            return false;
        };
        let Some((track_id, path)) = batch.next_target() else {
            return false;
        };
        if batch.format() != format
            || path.to_string_lossy() != output
            || std::fs::symlink_metadata(&path).is_ok()
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            crate::get_unified_engine(engine).bounce_stem(
                output,
                format,
                batch.render_options(track_id),
                asynchronous,
            )
        })
    }

    /// Phase 3: record the current stem's result. A published stem has to
    /// validate as a WAV before the queue advances; a failed bounce or an
    /// unusable file rolls the whole batch back, so a failure never leaves a
    /// partial set of stems behind.
    pub fn stem_batch_settle(&self, rendered: bool) -> String {
        let mut parked = self
            .stem_batch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(batch) = parked.as_mut() else {
            return "{\"code\":\"stem_batch_not_started\",\"retryable\":false}".to_owned();
        };
        if !rendered {
            if let Some((_, path)) = batch.next_target() {
                if std::fs::symlink_metadata(&path).is_ok() {
                    batch.rollback();
                    *parked = None;
                    return serde_json::json!({
                        "code": "stem_output_exists",
                        "path": path,
                        "retryable": false,
                        "restored_render_target": true,
                    })
                    .to_string();
                }
            }
        }
        // The armed stem is still the head of the queue: only `advance` moves it.
        let failure: Option<String> = match batch.next_target() {
            None => Some("stem batch had no armed target".to_owned()),
            Some((track_id, path)) => {
                if !rendered {
                    Some(format!("stem render failed for track {track_id}"))
                } else if !self.validate_render_output(path.to_string_lossy().as_ref(), false) {
                    Some(format!("stem output failed validation for track {track_id}"))
                } else {
                    batch.advance(path);
                    None
                }
            }
        };
        if let Some(message) = failure {
            batch.rollback();
            *parked = None;
            return serde_json::json!({
                "code": "stem_render_failed",
                "message": message,
                "retryable": true,
                "restored_render_target": true,
            })
            .to_string();
        }

        if batch.is_complete() {
            let (outputs, format) = (batch.outputs(), batch.format());
            *parked = None;
            return serde_json::json!({
                "ok": true,
                "state": "complete",
                "outputs": outputs,
                "format": format,
            })
            .to_string();
        }
        let (rendered_count, total) = batch.progress();
        serde_json::json!({"ok": true, "state": "stem_done", "index": rendered_count, "total": total})
            .to_string()
    }

    /// Aborts a batch and removes the completed stems it published.
    pub fn stem_batch_abort(&self) -> String {
        let mut parked = self
            .stem_batch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match parked.as_mut() {
            Some(batch) => {
                batch.rollback();
                *parked = None;
                serde_json::json!({"ok": true, "state": "aborted"}).to_string()
            }
            None => "{\"code\":\"stem_batch_not_started\",\"retryable\":false}".to_owned(),
        }
    }

    /// `(rendered, total)` for a running batch, or `None` when nothing is
    /// being exported. Stays a plain tuple so a polling surface can show
    /// progress without parsing a document every tick.
    pub fn stem_batch_progress(&self) -> Option<(u32, u32)> {
        let parked = self
            .stem_batch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        parked
            .as_ref()
            .map(|batch| batch.progress())
    }

    /// The blocking driver `hirari render stems` uses.
    ///
    /// Everything that decides *what* a stems export does — selection,
    /// naming, output validation, rollback — lives in `stem_batch_*`, which
    /// the GUI drives from its telemetry timer. This loop adds only the one
    /// thing a blocking caller has: it renders each stem with the
    /// engine's synchronous bounce instead of waiting on the engine's own
    /// bounce thread. The documents it returns are unchanged.
    pub fn bounce_stems_diagnostic_json(
        &self,
        output_dir: &str,
        format: u32,
        requested_track_ids: &[u32],
        tail_seconds: f32,
        pre_fader: bool,
        include_inserts: bool,
    ) -> String {
        let prepared = self.stem_batch_prepare(
            output_dir,
            format,
            requested_track_ids,
            tail_seconds,
            pre_fader,
            include_inserts,
        );
        if !stem_batch_succeeded(&prepared) {
            return prepared;
        }
        loop {
            let armed = self.stem_batch_next();
            if !stem_batch_succeeded(&armed) {
                return armed;
            }
            let armed_value = match serde_json::from_str::<serde_json::Value>(&armed) {
                Ok(value) => value,
                Err(_) => return stem_batch_unreadable(),
            };
            match armed_value
                .get("state")
                .and_then(serde_json::Value::as_str)
            {
                Some("complete") => {
                    return stem_batch_success_document(
                        &armed_value,
                        format,
                        tail_seconds,
                        pre_fader,
                        include_inserts,
                    );
                }
                Some("ready") => {
                    let output = match armed_value
                        .get("output")
                        .and_then(serde_json::Value::as_str)
                    {
                        Some(output) => output.to_owned(),
                        None => {
                            self.stem_batch_abort();
                            return stem_batch_unreadable();
                        }
                    };
                    let rendered = self.render_next_stem(&output, format, false);
                    let settled = self.stem_batch_settle(rendered);
                    if !stem_batch_succeeded(&settled) {
                        return settled;
                    }
                    let settled_value = match serde_json::from_str::<serde_json::Value>(&settled) {
                        Ok(value) => value,
                        Err(_) => return stem_batch_unreadable(),
                    };
                    if settled_value
                        .get("state")
                        .and_then(serde_json::Value::as_str)
                        == Some("complete")
                    {
                        return stem_batch_success_document(
                            &settled_value,
                            format,
                            tail_seconds,
                            pre_fader,
                            include_inserts,
                        );
                    }
                }
                _ => return armed,
            }
        }
    }

    /// Batch 554: explicit offline center-stem separation of a
    /// WAV file into vocal/accompaniment WAVs via the classical
    /// STFT center-mask prototype
    /// (`crate::center_stem_separation`). Mono input is treated
    /// as dual-mono; more than 2 channels are refused; outputs
    /// are always stereo PCM16. This is a bounded DSP path —
    /// no AI multi-stem model (declared). Returns a diagnostic
    /// JSON document (`ok`, backend, frames, RMS levels).
    pub fn separate_center_stems_diagnostic_json(
        &self,
        input_path: &str,
        vocal_path: &str,
        accompaniment_path: &str,
    ) -> String {
        let fail = |error: String| {
            serde_json::json!({ "ok": false, "error": error }).to_string()
        };
        let (stereo, sample_rate) = match decode_stereo_for_separation(input_path) {
            Ok(decoded) => decoded,
            Err(error) => return fail(error),
        };
        let (vocal, accompaniment) = match crate::center_stem_separation::separate_center_stems(
            &stereo,
            f64::from(sample_rate),
            &crate::center_stem_separation::CenterSeparationOptions::default(),
        ) {
            Ok(stems) => stems,
            Err(error) => return fail(error),
        };
        if let Err(error) =
            crate::export::write_wav_pcm16(std::path::Path::new(vocal_path), &vocal, sample_rate, 2)
        {
            return fail(format!("vocal write failed: {error:?}"));
        }
        if let Err(error) = crate::export::write_wav_pcm16(
            std::path::Path::new(accompaniment_path),
            &accompaniment,
            sample_rate,
            2,
        ) {
            return fail(format!("accompaniment write failed: {error:?}"));
        }
        let rms_dbfs = |signal: &[f32]| -> f64 {
            if signal.is_empty() {
                return -120.0;
            }
            let energy = signal
                .iter()
                .map(|v| f64::from(*v) * f64::from(*v))
                .sum::<f64>()
                / signal.len() as f64;
            if energy <= 0.0 {
                -120.0
            } else {
                (10.0 * energy.log10() * 10.0).round() / 10.0
            }
        };
        serde_json::json!({
            "ok": true,
            "backend": "classical_center_mask_v1",
            "frames": stereo.len() / 2,
            "sample_rate": sample_rate,
            "vocal_path": vocal_path,
            "accompaniment_path": accompaniment_path,
            "vocal_rms_dbfs": rms_dbfs(&vocal),
            "accompaniment_rms_dbfs": rms_dbfs(&accompaniment),
        })
        .to_string()
    }

    /// Batch 556: explicit offline four-stem separation of a
    /// WAV file via the classical STFT separator
    /// (`crate::center_stem_separation::separate_four_stems`),
    /// writing `<stem>_vocals.wav`, `_drums.wav`, `_bass.wav`
    /// and `_other.wav` beside the input. Same input rules as
    /// the center separation. Returns a diagnostic JSON
    /// document with per-plane RMS levels.
    pub fn separate_four_stems_diagnostic_json(&self, input_path: &str) -> String {
        let fail = |error: String| {
            serde_json::json!({ "ok": false, "error": error }).to_string()
        };
        let (stereo, sample_rate) = match decode_stereo_for_separation(input_path) {
            Ok(decoded) => decoded,
            Err(error) => return fail(error),
        };
        let planes = match crate::center_stem_separation::separate_four_stems(
            &stereo,
            f64::from(sample_rate),
            &crate::center_stem_separation::CenterSeparationOptions::default(),
        ) {
            Ok(planes) => planes,
            Err(error) => return fail(error),
        };
        let input = std::path::Path::new(input_path);
        let dir = input.parent().unwrap_or_else(|| std::path::Path::new("."));
        let stem = input
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("mix");
        let rms_dbfs = |signal: &[f32]| -> f64 {
            if signal.is_empty() {
                return -120.0;
            }
            let energy = signal
                .iter()
                .map(|v| f64::from(*v) * f64::from(*v))
                .sum::<f64>()
                / signal.len() as f64;
            if energy <= 0.0 {
                -120.0
            } else {
                (10.0 * energy.log10() * 10.0).round() / 10.0
            }
        };
        let mut paths = serde_json::Map::new();
        let mut levels = serde_json::Map::new();
        for (name, signal) in [
            ("vocals", &planes.vocals),
            ("drums", &planes.drums),
            ("bass", &planes.bass),
            ("other", &planes.other),
        ] {
            let out_path = dir.join(format!("{stem}_{name}.wav"));
            if let Err(error) =
                crate::export::write_wav_pcm16(&out_path, signal, sample_rate, 2)
            {
                return fail(format!("{name} write failed: {error:?}"));
            }
            paths.insert(
                name.to_owned(),
                serde_json::Value::String(out_path.to_string_lossy().into_owned()),
            );
            levels.insert(
                name.to_owned(),
                serde_json::json!((10.0 * rms_dbfs(signal)).round() / 10.0),
            );
        }
        serde_json::json!({
            "ok": true,
            "backend": "classical_four_stem_v1",
            "frames": stereo.len() / 2,
            "sample_rate": sample_rate,
            "paths": paths,
            "rms_dbfs": levels,
        })
        .to_string()
    }

    // --- RUST-POWERED PERSISTENCE (Point 3) ---
}
