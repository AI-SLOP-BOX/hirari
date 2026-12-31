

impl HirariCore {


    fn run_region_process(
        &self,
        tid: u32,
        rid: u32,
        plan: RegionProcessPlan,
    ) -> Result<RegionProcessOutcome, &'static str> {
        use crate::region_jobs::PreparedRegionAudio;

        if tid == 0 || rid == 0 {
            return Err("no_region");
        }
        // Param refusals for fixed ops come before any engine/project
        // access: an invalid op must not touch (or even read) the region.
        if let RegionProcessPlan::Fixed { ops, .. } = &plan {
            for op in ops {
                op.validate()?;
            }
        }
        let _project = self
            .project_transaction
            .lock()
            .map_err(|_| "project_busy")?;
        let engine = self.engine_opt().ok_or("engine_unavailable")?;
        if engine.is_undo_transaction_active() {
            return Err("undo_transaction_active");
        }
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).map_err(|_| "no_region")?;
        let region = layout
            .as_array()
            .and_then(|tracks| {
                tracks.iter().find(|track| {
                    track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid))
                })
            })
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| {
                regions.iter().find(|region| {
                    region.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(rid))
                })
            })
            .ok_or("no_region")?
            .clone();
        if region
            .get("locked")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
        {
            return Err("region_locked");
        }
        let loop_count = region
            .get("loop_count")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        let reverse = region
            .get("reverse")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let warp_ratio = region
            .get("warp_ratio")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0);
        let pitch = region
            .get("pitch_semitones")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        let has_warp_markers = region
            .get("warp_markers")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|markers| !markers.is_empty());
        if loop_count != 1
            || reverse
            || !warp_ratio.is_finite()
            || (warp_ratio - 1.0).abs() > 1.0e-9
            || has_warp_markers
            || !pitch.is_finite()
            || pitch.abs() > 1.0e-6
        {
            return Err("unsupported_region");
        }
        let len = region
            .get("len")
            .or_else(|| region.get("length"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let source_length = region
            .get("source_length")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let span_frames = if source_length > 0 {
            source_length
        } else {
            len
        };
        if span_frames == 0 {
            return Err("region_silent");
        }
        let source_offset = region
            .get("source_offset")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let channels = engine.get_region_channel_count(tid, rid);
        if channels == 0 || channels > 32 {
            return Err("region_audio_read_failed");
        }
        // Bound the in-memory span (flatten's 64M-frame take cap, counted
        // in samples here so multi-channel spans stay bounded too).
        const MAX_PROCESS_SAMPLES: u64 = 64 * 1024 * 1024;
        if span_frames
            .checked_mul(u64::from(channels))
            .map_or(true, |samples| samples > MAX_PROCESS_SAMPLES)
        {
            return Err("region_span_too_large");
        }
        let source_rate = engine.get_region_sample_rate(tid, rid);
        if !source_rate.is_finite() || !(8_000.0..=384_000.0).contains(&source_rate) {
            return Err("unsupported_region");
        }
        let rounded_rate = source_rate.round();
        if (source_rate - rounded_rate).abs() > 0.5 {
            return Err("unsupported_region");
        }
        let rate_u32 = rounded_rate as u32;
        if rate_u32 == 0 {
            return Err("unsupported_region");
        }

        // Resolve the ops and the persisted history before reading audio:
        // an unknown operation or empty chain must leave the region alone.
        let preview_only = matches!(
            &plan,
            RegionProcessPlan::PreviewFromHistory | RegionProcessPlan::DryPreview
        );
        let (ops, undo_label, file_name, kept_steps) = match plan {
            RegionProcessPlan::Fixed {
                ops,
                undo_label,
                file_name,
            } => (ops, undo_label, file_name, None),
            RegionProcessPlan::DryPreview => (Vec::new(), "Preview DOP Source", "dry", None),
            RegionProcessPlan::FromHistory | RegionProcessPlan::PreviewFromHistory => {
                let history = region
                    .get("processing_history")
                    .and_then(serde_json::Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut ops = Vec::new();
                let mut kept = Vec::new();
                for step in &history {
                    let id = step
                        .get("id")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0) as u32;
                    let operation = step
                        .get("operation")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    let parameter = step
                        .get("parameter")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(0.0) as f32;
                    let enabled = step
                        .get("enabled")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    if !enabled {
                        kept.push((id, operation.to_owned(), parameter, false));
                        continue;
                    }
                    let op = RegionProcessOp::from_processing_step(operation, parameter)
                        .ok_or("unsupported_processing_operation")?;
                    op.validate()?;
                    ops.push(op);
                }
                if ops.is_empty() {
                    return Err("no_enabled_processing_steps");
                }
                (ops, "Apply Processing Chain", "chain", Some(kept))
            }
        };

        // Read the audible span per channel at the native source rate,
        // in bounded chunks (the flatten-comp pattern).
        let channels_usize = channels as usize;
        let mut span_usize = usize::try_from(span_frames).map_err(|_| "region_span_too_large")?;
        let mut interleaved = vec![0.0f32; span_usize * channels_usize];
        const READ_CHUNK_FRAMES: u64 = 8192;
        let mut written: u64 = 0;
        while written < span_frames {
            let frames = (span_frames - written).min(READ_CHUNK_FRAMES);
            let start_frame = source_offset
                .checked_add(written)
                .ok_or("region_audio_read_failed")?;
            let audio = engine.get_region_audio_interleaved_range(
                tid,
                rid,
                start_frame,
                frames as u32,
                channels,
            );
            if audio.len() != frames as usize * channels_usize {
                return Err("region_audio_read_failed");
            }
            let base = written as usize * channels_usize;
            interleaved[base..base + audio.len()].copy_from_slice(&audio);
            written += frames;
        }

        let mut outcome = RegionProcessOutcome {
            peak_before: 0.0,
            gain_applied: 0.0,
            dc_removed: Vec::new(),
            changed: false,
            applied: 0,
        };
        for op in ops {
            match op {
                RegionProcessOp::Normalize { target_dbfs } => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if peak == 0.0 || !peak.is_finite() {
                        return Err("region_silent");
                    }
                    let target_linear = 10f64.powf(target_dbfs / 20.0) as f32;
                    let gain = target_linear / peak;
                    for sample in &mut interleaved {
                        *sample = (*sample * gain).clamp(-1.0, 1.0);
                    }
                    if outcome.applied == 0 {
                        outcome.peak_before = peak;
                    }
                    outcome.gain_applied = gain;
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::Gain { db } => {
                    // Exact linear factor, no clamping/limiting: samples
                    // above 0 dBFS stay above it in the float span.
                    let factor = 10f64.powf(db / 20.0) as f32;
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if outcome.applied == 0 {
                        outcome.peak_before = peak;
                    }
                    outcome.gain_applied = factor;
                    if factor == 1.0 || peak == 0.0 {
                        // No-op step (0 dB, or silence stays silence):
                        // it applies nothing and changes nothing.
                        continue;
                    }
                    for sample in &mut interleaved {
                        *sample *= factor;
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::Silence => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if outcome.applied == 0 {
                        outcome.peak_before = peak;
                    }
                    if peak == 0.0 {
                        continue;
                    }
                    for sample in &mut interleaved {
                        *sample = 0.0;
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::RemoveDc => {
                    let mut means = vec![0.0f64; channels_usize];
                    for frame in 0..span_usize {
                        for channel in 0..channels_usize {
                            means[channel] +=
                                f64::from(interleaved[frame * channels_usize + channel]);
                        }
                    }
                    for mean in &mut means {
                        *mean /= span_frames as f64;
                    }
                    outcome.dc_removed = means.clone();
                    if means.iter().all(|mean| mean.abs() < 1.0e-6) {
                        // No-op success (this also covers all-zero silence).
                        continue;
                    }
                    for frame in 0..span_usize {
                        for channel in 0..channels_usize {
                            interleaved[frame * channels_usize + channel] -= means[channel] as f32;
                        }
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::PitchShift {
                    semitones,
                    preserve_formant,
                } => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if semitones.abs() < 1.0e-9 || peak == 0.0 {
                        continue;
                    }
                    pitch_shift_interleaved(
                        &mut interleaved,
                        channels_usize,
                        span_usize,
                        source_rate,
                        semitones as f32,
                        preserve_formant,
                    )?;
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::FormantShift { semitones } => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if semitones.abs() < 1.0e-9 || peak == 0.0 {
                        continue;
                    }
                    formant_shift_interleaved(
                        &mut interleaved,
                        channels_usize,
                        span_usize,
                        source_rate,
                        semitones as f32,
                    )?;
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::FadeIn { seconds } => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    let frames = ((f64::from(seconds) * f64::from(rate_u32)).round() as usize)
                        .clamp(2, span_usize);
                    if seconds <= 0.0 || peak == 0.0 || span_usize <= 1 {
                        continue;
                    }
                    for frame in 0..frames {
                        let phase = std::f64::consts::PI * frame as f64 / frames as f64;
                        let gain = (0.5 - 0.5 * phase.cos()) as f32;
                        for channel in 0..channels_usize {
                            interleaved[frame * channels_usize + channel] *= gain;
                        }
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::FadeOut { seconds } => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    let frames = ((f64::from(seconds) * f64::from(rate_u32)).round() as usize)
                        .clamp(2, span_usize);
                    if seconds <= 0.0 || peak == 0.0 || span_usize <= 1 {
                        continue;
                    }
                    for frame in 0..frames {
                        let phase = std::f64::consts::PI * frame as f64 / frames as f64;
                        let gain = (0.5 - 0.5 * phase.cos()) as f32;
                        let target = span_usize - 1 - frame;
                        for channel in 0..channels_usize {
                            interleaved[target * channels_usize + channel] *= gain;
                        }
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::Reverse => {
                    if span_usize <= 1 {
                        continue;
                    }
                    for frame in 0..span_usize / 2 {
                        let other = span_usize - 1 - frame;
                        for channel in 0..channels_usize {
                            interleaved.swap(
                                frame * channels_usize + channel,
                                other * channels_usize + channel,
                            );
                        }
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::InvertPhase => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if outcome.applied == 0 {
                        outcome.peak_before = peak;
                    }
                    if peak == 0.0 {
                        continue;
                    }
                    for sample in &mut interleaved {
                        *sample = -*sample;
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::MonoSum => {
                    if apply_mono_sum(&mut interleaved, channels_usize, span_usize) {
                        outcome.applied += 1;
                        outcome.changed = true;
                    }
                }
                RegionProcessOp::NormalizeLoudness { target_lufs } => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if peak == 0.0 || !peak.is_finite() {
                        continue;
                    }
                    let Some(measured) = crate::export::integrated_lufs_for_export(
                        &interleaved,
                        channels as u16,
                        rate_u32,
                    ) else {
                        return Err("region_too_short_for_loudness");
                    };
                    if !measured.is_finite() || measured <= -69.9 {
                        return Err("region_silent");
                    }
                    let gain_db = (f64::from(target_lufs) - f64::from(measured)).clamp(-24.0, 24.0);
                    let factor = 10f64.powf(gain_db / 20.0) as f32;
                    if (factor - 1.0).abs() < 1.0e-6 {
                        continue;
                    }
                    if outcome.applied == 0 {
                        outcome.peak_before = peak;
                    }
                    outcome.gain_applied = factor;
                    for sample in &mut interleaved {
                        *sample = (*sample * factor).clamp(-1.0, 1.0);
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::StereoWidth { width } => {
                    if !width.is_finite()
                        || (width - 1.0).abs() < 1.0e-6
                        || !apply_stereo_width(&mut interleaved, channels_usize, span_usize, width)
                    {
                        continue;
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::TimeStretch { ratio } => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if !ratio.is_finite() || !(0.25..=4.0).contains(&ratio) || peak == 0.0 {
                        continue;
                    }
                    if (ratio - 1.0).abs() < 1.0e-6 {
                        continue;
                    }
                    if outcome.applied == 0 {
                        outcome.peak_before = peak;
                    }
                    time_stretch_interleaved(
                        &mut interleaved,
                        channels_usize,
                        span_usize,
                        source_rate,
                        ratio,
                    )?;
                    span_usize = interleaved.len() / channels_usize;
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::SwapChannels => {
                    if channels_usize < 2 {
                        continue;
                    }
                    let mut differs = false;
                    for frame in 0..span_usize {
                        for channel in (0..channels_usize).step_by(2) {
                            if channel + 1 < channels_usize
                                && interleaved[frame * channels_usize + channel]
                                    != interleaved[frame * channels_usize + channel + 1]
                            {
                                differs = true;
                                break;
                            }
                        }
                        if differs {
                            break;
                        }
                    }
                    if !differs {
                        continue;
                    }
                    for frame in 0..span_usize {
                        for channel in (0..channels_usize).step_by(2) {
                            if channel + 1 < channels_usize {
                                interleaved.swap(
                                    frame * channels_usize + channel,
                                    frame * channels_usize + channel + 1,
                                );
                            }
                        }
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
            }
        }
        if preview_only {
            engine.set_preview_sample(&interleaved, source_rate);
            engine.trigger_preview_sample();
            return Ok(outcome);
        }
        if !outcome.changed {
            return Ok(outcome);
        }

        // Write the processed span where rendered audio lives, prove it
        // decodes through the same PreparedRegionAudio pipeline flatten
        // uses, then swap it into the region inside one undo
        // transaction. `PreparedRegionAudio::commit` creates a *new*
        // region (the flatten shape), so the in-place swap goes through
        // `replace_region_audio`, which preserves region identity and
        // properties; on any failure the transaction aborts and the
        // written file is removed.
        let directory = Self::create_render_in_place_directory(None)
            .map_err(|_| "region_process_storage_failed")?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "region_process_storage_failed")?
            .as_nanos();
        let path = directory.join(format!(
            "region-process-{file_name}-{}-{stamp}.wav",
            std::process::id()
        ));
        let cleanup = |path: &std::path::Path, directory: &std::path::Path| {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_dir(directory);
        };
        let write_result = (|| -> Result<(), &'static str> {
            let mut writer = crate::recording_stream::StreamingRecordingWriter::create_float32(
                &path,
                rate_u32,
                channels as u16,
            )
            .map_err(|_| "region_process_storage_failed")?;
            writer
                .append_interleaved(&interleaved)
                .map_err(|_| "region_process_storage_failed")?;
            writer
                .finalize()
                .map(|_| ())
                .map_err(|_| "region_process_storage_failed")
        })();
        if let Err(code) = write_result {
            cleanup(&path, &directory);
            return Err(code);
        }
        let path_str = match path.to_str() {
            Some(path_str) => path_str.to_owned(),
            None => {
                cleanup(&path, &directory);
                return Err("region_process_storage_failed");
            }
        };
        if PreparedRegionAudio::decode(&path_str).is_none() {
            cleanup(&path, &directory);
            return Err("region_replace_failed");
        }
        self.begin_undo_transaction(undo_label);
        if !engine.is_undo_transaction_active() {
            cleanup(&path, &directory);
            return Err("region_replace_failed");
        }
        if !self.replace_region_audio(tid, rid, &path_str) {
            let _ = self.abort_undo_transaction();
            cleanup(&path, &directory);
            return Err("region_replace_failed");
        }
        if let Some(kept) = kept_steps {
            let borrowed: Vec<(u32, &str, f32, bool)> = kept
                .iter()
                .map(|(id, operation, parameter, enabled)| {
                    (*id, operation.as_str(), *parameter, *enabled)
                })
                .collect();
            if !engine.set_region_processing_history(tid, rid, &borrowed) {
                let _ = self.abort_undo_transaction();
                cleanup(&path, &directory);
                return Err("processing_history_update_failed");
            }
        }
        if self.end_undo_transaction() {
            Ok(outcome)
        } else {
            let _ = self.abort_undo_transaction();
            cleanup(&path, &directory);
            Err("region_replace_failed")
        }
    }

    // ---- Direct Offline Processing chain editing ----

    fn read_region_processing_steps(
        &self,
        tid: u32,
        rid: u32,
    ) -> Option<Vec<(u32, String, f32, bool)>> {
        if tid == 0 || rid == 0 {
            return None;
        }
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        let region = layout
            .as_array()?
            .iter()
            .find(|track| {
                track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid))
            })?
            .get("regions")?
            .as_array()?
            .iter()
            .find(|region| {
                region.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(rid))
            })?
            .clone();
        let mut steps = Vec::new();
        if let Some(history) = region
            .get("processing_history")
            .and_then(serde_json::Value::as_array)
        {
            for step in history {
                let id = step.get("id").and_then(serde_json::Value::as_u64)? as u32;
                let operation = step
                    .get("operation")
                    .and_then(serde_json::Value::as_str)?
                    .to_owned();
                let parameter = step.get("parameter").and_then(serde_json::Value::as_f64)? as f32;
                let enabled = step.get("enabled").and_then(serde_json::Value::as_bool)?;
                steps.push((id, operation, parameter, enabled));
            }
        }
        Some(steps)
    }

    fn write_region_processing_steps(
        &self,
        tid: u32,
        rid: u32,
        steps: &[(u32, String, f32, bool)],
    ) -> bool {
        if steps.len() > crate::region_processing_history::STEP_CAP {
            return false;
        }
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let borrowed: Vec<(u32, &str, f32, bool)> = steps
            .iter()
            .map(|(id, operation, parameter, enabled)| {
                (*id, operation.as_str(), *parameter, *enabled)
            })
            .collect();
        engine.set_region_processing_history(tid, rid, &borrowed)
    }

    /// The persisted processing chain of one region for panels and
    /// diagnostics: `{ "ok": bool, "track_id", "region_id", "steps": [
    /// { "id", "operation", "parameter", "enabled" } ] }`.
    pub fn region_processing_history_json(&self, tid: u32, rid: u32) -> String {
        match self.read_region_processing_steps(tid, rid) {
            Some(steps) => {
                let steps: Vec<serde_json::Value> = steps
                    .iter()
                    .map(|(id, operation, parameter, enabled)| {
                        serde_json::json!({
                            "id": id,
                            "operation": operation,
                            "parameter": parameter,
                            "enabled": enabled,
                        })
                    })
                    .collect();
                serde_json::json!({
                    "ok": true,
                    "track_id": tid,
                    "region_id": rid,
                    "steps": steps,
                })
                .to_string()
            }
            None => serde_json::json!({
                "ok": false,
                "code": "no_region",
                "track_id": tid,
                "region_id": rid,
            })
            .to_string(),
        }
    }

    /// Inserts a processing step, or replaces the step with the same id.
    /// The chain edit is a direct store publication, not an undo entry.
    pub fn upsert_region_processing_step(
        &self,
        tid: u32,
        rid: u32,
        step_id: u32,
        operation: &str,
        parameter: f32,
        enabled: bool,
    ) -> bool {
        if tid == 0
            || rid == 0
            || step_id == 0
            || operation.is_empty()
            || operation.len() > crate::region_processing_history::OPERATION_MAX
            || !parameter.is_finite()
        {
            return false;
        }
        let Some(mut steps) = self.read_region_processing_steps(tid, rid) else {
            return false;
        };
        if let Some(step) = steps.iter_mut().find(|(id, ..)| *id == step_id) {
            *step = (step_id, operation.to_owned(), parameter, enabled);
        } else {
            if steps.len() >= crate::region_processing_history::STEP_CAP {
                return false;
            }
            steps.push((step_id, operation.to_owned(), parameter, enabled));
        }
        self.write_region_processing_steps(tid, rid, &steps)
    }

    /// Flips one processing step between enabled and bypassed.
    pub fn toggle_region_processing_step(&self, tid: u32, rid: u32, step_id: u32) -> bool {
        let Some(mut steps) = self.read_region_processing_steps(tid, rid) else {
            return false;
        };
        let Some(step) = steps.iter_mut().find(|(id, ..)| *id == step_id) else {
            return false;
        };
        step.3 = !step.3;
        self.write_region_processing_steps(tid, rid, &steps)
    }

    /// Moves one processing step by `offset` positions in the chain.
    pub fn move_region_processing_step(
        &self,
        tid: u32,
        rid: u32,
        step_id: u32,
        offset: i32,
    ) -> bool {
        if offset == 0 {
            return false;
        }
        let Some(mut steps) = self.read_region_processing_steps(tid, rid) else {
            return false;
        };
        let Some(index) = steps.iter().position(|(id, ..)| *id == step_id) else {
            return false;
        };
        let target = index as i64 + i64::from(offset);
        if target < 0 || target >= steps.len() as i64 {
            return false;
        }
        steps.swap(index, target as usize);
        self.write_region_processing_steps(tid, rid, &steps)
    }

    /// Removes one processing step from the chain.
    pub fn remove_region_processing_step(&self, tid: u32, rid: u32, step_id: u32) -> bool {
        let Some(mut steps) = self.read_region_processing_steps(tid, rid) else {
            return false;
        };
        let Some(index) = steps.iter().position(|(id, ..)| *id == step_id) else {
            return false;
        };
        steps.remove(index);
        self.write_region_processing_steps(tid, rid, &steps)
    }

}
