

impl HirariCore {

    /// File extension for a queued codec's published output. WAV keeps
    /// today's `.wav`; AAC publishes an MP4/m4a container (`.m4a`),
    /// matching the lossy writer's `ipod` muxer.
    fn export_queue_codec_extension(codec: &crate::export::Codec) -> &'static str {
        match codec {
            crate::export::Codec::WAV => "wav",
            crate::export::Codec::AIFF => "aiff",
            crate::export::Codec::FLAC => "flac",
            crate::export::Codec::MP3 => "mp3",
            crate::export::Codec::AAC => "m4a",
        }
    }

    /// FFmpeg presence probe, the same `-version` spawn the lossy
    /// writer tests use. Symphonia decodes but never encodes, so every
    /// non-PCM codec here is ffmpeg-backed.
    fn export_queue_ffmpeg_available() -> bool {
        std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_ok()
    }

    /// Pure ffmpeg gate decision (test seam: callers pass presence in).
    /// Returns the failure code/message when the codec needs ffmpeg and
    /// it is absent; AIFF (native PCM writer) and WAV never gate.
    fn export_queue_ffmpeg_gate(
        codec: &crate::export::Codec,
        ffmpeg_present: bool,
    ) -> Option<(&'static str, String)> {
        let needs_ffmpeg = matches!(
            codec,
            crate::export::Codec::FLAC | crate::export::Codec::MP3 | crate::export::Codec::AAC
        );
        if needs_ffmpeg && !ffmpeg_present {
            Some((
                "ffmpeg_unavailable",
                format!(
                    "ffmpeg is required to encode {codec:?} export queue jobs; install ffmpeg and retry"
                ),
            ))
        } else {
            None
        }
    }

    /// Production gate: short-circuits without spawning ffmpeg for
    /// codecs that never need it (WAV starts stay off the process
    /// table — the UI poll must not block on a probe).
    fn export_queue_ffmpeg_gate_for(
        codec: &crate::export::Codec,
    ) -> Option<(&'static str, String)> {
        if !matches!(
            codec,
            crate::export::Codec::FLAC | crate::export::Codec::MP3 | crate::export::Codec::AAC
        ) {
            return None;
        }
        Self::export_queue_ffmpeg_gate(codec, Self::export_queue_ffmpeg_available())
    }

    /// Unique PCM16 scratch WAV in the output folder for one non-WAV
    /// job's bounce. Hidden (dot-prefixed) so a queue run directory
    /// listing never mistakes it for a published job file.
    fn export_queue_scratch_path(output: &std::path::Path) -> std::path::PathBuf {
        let nonce = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        );
        let mut candidate = output.join(format!(".hirari-queue-{nonce}.wav"));
        let mut suffix = 2usize;
        while candidate.exists() {
            candidate = output.join(format!(".hirari-queue-{nonce}_{suffix}.wav"));
            suffix += 1;
        }
        candidate
    }

    /// Encodes one rendered scratch WAV to the job codec's final path
    /// through the existing writers: AIFF-PCM16 natively, FLAC and
    /// MP3/AAC through ffmpeg. The decoded rate/channels are the
    /// bounce's truth (the UI job rate is a rounded claim). Lossy
    /// bitrate validity is re-checked by the lossy writer itself.
    fn encode_export_queue_render(
        job: &crate::export::ExportJob,
        scratch_wav: &std::path::Path,
        final_path: &std::path::Path,
    ) -> Result<Option<crate::export::LoudnessNormalizeOutcome>, String> {
        let (samples, sample_rate, channels, _) =
            crate::preview_audio_runtime::decode_audio_channels(scratch_wav).map_err(|error| {
                format!("could not decode rendered WAV for {:?} export: {error}", job.codec)
            })?;
        let sample_rate = sample_rate.round() as u32;
        let channels = u16::try_from(channels).map_err(|_| {
            format!("rendered WAV channel count is unsupported for {:?} export", job.codec)
        })?;
        if !(8_000..=384_000).contains(&sample_rate) || channels == 0 {
            return Err(format!(
                "rendered WAV format is unsupported for {:?} export",
                job.codec
            ));
        }
        // Batch 427: the outcome-returning prepare — the settle JSON
        // carries the loudness outcome to the poll caption, so the UI
        // no longer recomputes it measure-only from the scratch.
        let (prepared, loudness_outcome) = if job.normalize {
            let (prepared, outcome) =
                crate::export::prepare_loudness_normalized_export_buffer_with_outcome(
                    &samples,
                    job.bit_depth,
                    sample_rate,
                    channels,
                    job.lufs_target,
                    false,
                )
                .map_err(|error| {
                    format!("{:?} export preparation failed: {error:?}", job.codec)
                })?;
            (prepared, Some(outcome))
        } else {
            (
                crate::export::prepare_export_buffer(&samples, job.bit_depth, false, false)
                    .map_err(|error| {
                        format!("{:?} export preparation failed: {error:?}", job.codec)
                    })?,
                None,
            )
        };
        let encoded = match job.codec {
            crate::export::Codec::WAV => Err("WAV queue jobs do not encode".into()),
            crate::export::Codec::AIFF => {
                crate::export::write_aiff_pcm16(final_path, &prepared, sample_rate, channels)
                    .map_err(|error| format!("AIFF encoding failed: {error:?}"))
            }
            crate::export::Codec::FLAC => {
                crate::export::export_interleaved_buffer_to_flac(
                    final_path,
                    &prepared,
                    sample_rate,
                    channels,
                    true,
                )
                .map_err(|error| format!("ffmpeg FLAC encoding failed: {error:?}"))
            }
            crate::export::Codec::MP3 | crate::export::Codec::AAC => {
                let lossy_codec = if matches!(job.codec, crate::export::Codec::MP3) {
                    crate::export::LossyAudioCodec::Mp3
                } else {
                    crate::export::LossyAudioCodec::Aac
                };
                let settings = crate::export::LossyExportSettings {
                    bit_rate_kbps: job.bitrate_kbps,
                    high_quality: true,
                    metadata: None,
                };
                if !settings.validate(lossy_codec) {
                    return Err(format!(
                        "invalid {:?} bitrate {} kbps for export queue job",
                        job.codec, job.bitrate_kbps
                    ));
                }
                crate::export::export_interleaved_buffer_to_lossy(
                    final_path,
                    &prepared,
                    sample_rate,
                    channels,
                    lossy_codec,
                    &settings,
                    true,
                )
                .map_err(|error| format!("ffmpeg {:?} encoding failed: {error:?}", job.codec))
            }
        };
        encoded.map(|()| loudness_outcome)
    }

    /// The `loudness` document carried on settle/execute responses
    /// (batch 427 shape, shared with the synchronous executor in
    /// batch 441): applied gain, achieved loudness when measured,
    /// capped/fallback flags, ceiling, and the job's target.
    fn loudness_outcome_document(
        outcome: &crate::export::LoudnessNormalizeOutcome,
        target_lufs: f32,
    ) -> serde_json::Value {
        serde_json::json!({
            "applied_db": outcome.applied_db,
            "achieved_lufs": outcome.achieved_lufs,
            "ceiling_capped": outcome.ceiling_capped,
            "peak_normalized_fallback": outcome.peak_normalized_fallback,
            "ceiling_dbtp": outcome.ceiling_dbtp,
            "target_lufs": target_lufs,
        })
    }

    fn export_codec_from_name(name: &str) -> Option<crate::export::Codec> {
        match name.to_ascii_uppercase().as_str() {
            "WAV" => Some(crate::export::Codec::WAV),
            "AIFF" => Some(crate::export::Codec::AIFF),
            "FLAC" => Some(crate::export::Codec::FLAC),
            "MP3" => Some(crate::export::Codec::MP3),
            "AAC" => Some(crate::export::Codec::AAC),
            _ => None,
        }
    }

    /// Pre-bounce ffmpeg gate for the single Mix/Cycle export path
    /// (the queue gates inside its start call). WAV/AIFF never probe;
    /// FLAC/MP3/AAC fail explicitly naming ffmpeg instead of falling
    /// back to WAV after a wasted bounce.
    pub fn export_ffmpeg_gate_json(&self, codec: &str) -> String {
        let Some(codec) = Self::export_codec_from_name(codec) else {
            return serde_json::json!({
                "ok": false, "code": "invalid_export_codec", "retryable": false,
                "error": format!("unknown export codec {codec:?}")
            })
            .to_string();
        };
        match Self::export_queue_ffmpeg_gate_for(&codec) {
            Some((code, message)) => serde_json::json!({
                "ok": false, "code": code, "retryable": false, "error": message
            })
            .to_string(),
            None => serde_json::json!({"ok": true, "codec": format!("{codec:?}")}).to_string(),
        }
    }

    /// Encodes one single-export scratch WAV (rendered by the async
    /// bounce at PCM16) to its final codec path through the same
    /// writers the queue uses. The scratch file is consumed either
    /// way; a failed encode also removes the partial final file.
    /// WAV is rejected here: WAV singles bounce straight to their
    /// destination and never reach this path.
    pub fn encode_single_export_json(
        &self,
        codec: &str,
        bitrate_kbps: u32,
        scratch_wav: &str,
        final_path: &str,
    ) -> String {
        let fail = |code: &str, error: String| {
            serde_json::json!({"ok": false, "code": code, "retryable": false, "error": error})
                .to_string()
        };
        let Some(codec) = Self::export_codec_from_name(codec) else {
            return fail(
                "invalid_export_codec",
                format!("unknown export codec {codec:?}"),
            );
        };
        if matches!(codec, crate::export::Codec::WAV) {
            return fail(
                "invalid_export_codec",
                "WAV single exports bounce directly; encode_single_export is for FLAC/AIFF/MP3/AAC"
                    .to_owned(),
            );
        }
        if let Some((code, message)) = Self::export_queue_ffmpeg_gate_for(&codec) {
            let _ = std::fs::remove_file(scratch_wav);
            return fail(code, message);
        }
        let Ok(bitrate_kbps) = u16::try_from(bitrate_kbps) else {
            let _ = std::fs::remove_file(scratch_wav);
            return fail(
                "invalid_export_bitrate",
                format!("bitrate {bitrate_kbps} kbps is out of range"),
            );
        };
        let job = crate::export::ExportJob {
            name: std::path::Path::new(final_path)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("export")
                .to_owned(),
            codec: codec.clone(),
            bit_depth: 16,
            sample_rate: 48_000,
            normalize: false,
            lufs_target: -23.0,
            bitrate_kbps,
        };
        let scratch = std::path::Path::new(scratch_wav);
        let target = std::path::Path::new(final_path);
        let result = Self::encode_export_queue_render(&job, scratch, target);
        let _ = std::fs::remove_file(scratch);
        match result {
            Ok(_loudness) => serde_json::json!({
                "ok": true, "codec": format!("{codec:?}"), "path": final_path
            })
            .to_string(),
            Err(message) => {
                let _ = std::fs::remove_file(target);
                fail("encode_failed", message)
            }
        }
    }

    pub fn enqueue_export_job_json(&self, job_json: &str) -> String {
        let Ok(job) = serde_json::from_str::<crate::export::ExportJob>(job_json) else {
            return r#"{"ok":false,"code":"invalid_export_job","retryable":false}"#.into();
        };
        let Ok(mut queue) = self.export_queue.lock() else {
            return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
        };
        let before = queue.jobs.len();
        queue.add_job(job);
        serde_json::json!({"ok":queue.jobs.len() > before,"queued":queue.jobs.len(),"error":queue.last_error}).to_string()
    }

    pub fn export_queue_snapshot_json(&self) -> String {
        let Ok(queue) = self.export_queue.lock() else {
            return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
        };
        serde_json::json!({"ok":true,"jobs":queue.jobs,"last_error":queue.last_error}).to_string()
    }

    /// Runs queued jobs through the native project bounce graph. WAV
    /// jobs keep the historical direct bounce; AIFF/FLAC/MP3/AAC jobs
    /// bounce to a PCM16 scratch WAV and encode through the existing
    /// writers to a codec-extension final path. When ffmpeg is absent
    /// an ffmpeg-backed job fails explicitly (naming ffmpeg) instead of
    /// falling back to WAV or reporting fake success. Normalized
    /// non-WAV jobs also record their loudness outcome in the
    /// response's `loudness` array (batch 441, same document shape
    /// as the async settle) — WAV jobs' outcomes remain the poll's
    /// settle responsibility.
    pub fn execute_export_queue_json(&self, output_dir: &str) -> String {
        let output = std::path::Path::new(output_dir);
        if output.as_os_str().is_empty() || !output.is_dir() {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_export_directory",
                "retryable": false
            })
            .to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into();
        };
        let Ok(mut queue) = self.export_queue.lock() else {
            return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
        };
        let jobs = queue.jobs.clone();
        let mut completed = Vec::new();
        // Batch 441: normalized non-WAV jobs record their outcome
        // here ({name, path, loudness}) — previously the encode's
        // outcome was discarded, so CLI consumers could not honest-
        // caption a normalized sync execution.
        let mut loudness_outcomes: Vec<serde_json::Value> = Vec::new();
        let mut completed_count = 0usize;
        for job in jobs {
            let safe: String = job
                .name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            if safe.is_empty() {
                queue.last_error = Some("invalid export filename".into());
                return serde_json::json!({"ok":false,"code":"invalid_export_filename","completed":completed,"loudness":loudness_outcomes}).to_string();
            }
            if !matches!(job.codec, crate::export::Codec::WAV) {
                // Non-WAV: gate ffmpeg before spending a bounce, then
                // bounce to scratch and encode to the codec path.
                if let Some((code, message)) = Self::export_queue_ffmpeg_gate_for(&job.codec) {
                    queue.last_error = Some(message.clone());
                    return serde_json::json!({"ok":false,"code":code,"error":message,"completed":completed,"loudness":loudness_outcomes}).to_string();
                }
                let extension = Self::export_queue_codec_extension(&job.codec);
                let mut path = output.join(format!("{safe}.{extension}"));
                let mut suffix = 2usize;
                while path.exists()
                    || completed
                        .iter()
                        .any(|item: &String| item == path.to_string_lossy().as_ref())
                {
                    path = output.join(format!("{safe}_{suffix}.{extension}"));
                    suffix += 1;
                }
                let scratch = Self::export_queue_scratch_path(output);
                if !engine.bounce_project(scratch.to_string_lossy().as_ref(), 0) {
                    let _ = std::fs::remove_file(&scratch);
                    queue.last_error = Some(format!("native bounce failed for {}", job.name));
                    return serde_json::json!({"ok":false,"code":"bounce_failed","completed":completed,"loudness":loudness_outcomes}).to_string();
                }
                let encoded = Self::encode_export_queue_render(&job, &scratch, &path);
                if let Err(message) = &encoded {
                    let _ = std::fs::remove_file(&scratch);
                    let _ = std::fs::remove_file(&path);
                    queue.last_error = Some(message.clone());
                    return serde_json::json!({"ok":false,"code":"encode_failed","error":message,"completed":completed,"loudness":loudness_outcomes}).to_string();
                }
                if let Ok(Some(outcome)) = &encoded {
                    loudness_outcomes.push(serde_json::json!({
                        "name": job.name,
                        "path": path.to_string_lossy(),
                        "loudness": Self::loudness_outcome_document(outcome, job.lufs_target),
                    }));
                }
                let _ = std::fs::remove_file(&scratch);
                completed.push(path.to_string_lossy().to_string());
                completed_count += 1;
                continue;
            }
            // Never overwrite an existing render or collide two jobs with the
            // same display name.  The queue remains transactional: completed
            // jobs are removed only after every queued job has succeeded.
            let mut path = output.join(format!("{safe}.wav"));
            let mut suffix = 2usize;
            while path.exists()
                || completed
                    .iter()
                    .any(|item: &String| item == path.to_string_lossy().as_ref())
            {
                path = output.join(format!("{safe}_{suffix}.wav"));
                suffix += 1;
            }
            if !engine.bounce_project(path.to_string_lossy().as_ref(), 0) {
                queue.last_error = Some(format!("native bounce failed for {}", job.name));
                return serde_json::json!({"ok":false,"code":"bounce_failed","completed":completed,"loudness":loudness_outcomes}).to_string();
            }
            completed.push(path.to_string_lossy().to_string());
            completed_count += 1;
        }
        queue.jobs.drain(..completed_count);
        queue.last_error = None;
        serde_json::json!({"ok":true,"completed":completed,"loudness":loudness_outcomes}).to_string()
    }

    /// Destination for one queued job: the sync executor's safe-name and
    /// collision-suffix rules. The `completed` list the sync loop needs
    /// is unnecessary here — jobs run strictly one at a time, so every
    /// earlier job's file is already published on disk (or was dropped
    /// without a file) by the time the next destination is chosen.
    fn export_queue_destination_path(
        output: &std::path::Path,
        job_name: &str,
        extension: &str,
    ) -> Result<std::path::PathBuf, (&'static str, String)> {
        let safe: String = job_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if safe.is_empty() {
            return Err(("invalid_export_filename", "invalid export filename".into()));
        }
        let mut path = output.join(format!("{safe}.{extension}"));
        let mut suffix = 2usize;
        while path.exists() {
            path = output.join(format!("{safe}_{suffix}.{extension}"));
            suffix += 1;
        }
        Ok(path)
    }

    /// Starts the front queued job on the asynchronous bounce worker and
    /// returns immediately — the UI-side counterpart of
    /// `queue_audio_export`, so the poll that starts a job never renders.
    ///
    /// Semantics differ deliberately from the synchronous
    /// `execute_export_queue_json` above (which stays transactional for
    /// the CLI caller): the front job is *peeked*, not popped. It leaves
    /// the queue only when the UI settles it via
    /// `finish_export_queue_job_json` — `completed` removes exactly that
    /// job; `failed`/`cancelled` drop it and set/stop (see there).
    /// Pre-start validation failures (codec, filename, busy engine,
    /// unqueueable destination) remove nothing and keep the job queued.
    /// The queue lock is held only to peek and to stamp errors, never
    /// across the bounce.
    pub fn start_next_export_queue_job_json(&self, output_dir: &str) -> String {
        let output = std::path::Path::new(output_dir);
        if output.as_os_str().is_empty() || !output.is_dir() {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_export_directory",
                "retryable": false
            })
            .to_string();
        }
        let Some(_engine) = self.engine_opt() else {
            return r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into();
        };
        // One bounce at a time: the render worker is the single-flight
        // guard the UI flags mirror, so refuse to stack a second queue
        // job onto an in-flight (or paused) bounce.
        if self
            .bounce_snapshot()
            .is_some_and(|snapshot| matches!(snapshot.state, 1 | 2 | 6))
        {
            let queued = self
                .export_queue
                .lock()
                .map(|queue| queue.jobs.len())
                .unwrap_or(0);
            return serde_json::json!({
                "ok": false,
                "code": "bounce_busy",
                "retryable": true,
                "queued": queued
            })
            .to_string();
        }
        // Short lock: peek the front job and resolve its destination.
        // Non-WAV jobs bounce to a PCM16 scratch WAV (the bounce worker
        // only publishes WAV containers); `pending_encode` carries the
        // scratch + codec final path to the settle in
        // `finish_export_queue_job_json`, which encodes post-bounce.
        let (job, destination, bounce_destination, queued) = {
            let Ok(mut queue) = self.export_queue.lock() else {
                return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
            };
            let Some(job) = queue.jobs.first().cloned() else {
                return serde_json::json!({"ok":true,"started":false,"queued":0}).to_string();
            };
            // Pre-bounce ffmpeg gate: an absent encoder fails the run
            // here (job stays queued, run stops) instead of rendering
            // a whole mix that cannot be encoded.
            if let Some((code, message)) = Self::export_queue_ffmpeg_gate_for(&job.codec) {
                queue.last_error = Some(message.clone());
                return serde_json::json!({
                    "ok": false,
                    "code": code,
                    "error": message,
                    "queued": queue.jobs.len()
                })
                .to_string();
            }
            let extension = Self::export_queue_codec_extension(&job.codec);
            match Self::export_queue_destination_path(output, &job.name, extension) {
                Ok(destination) => {
                    let queued = queue.jobs.len();
                    let bounce_destination =
                        if matches!(job.codec, crate::export::Codec::WAV) {
                            queue.pending_encode = None;
                            destination.clone()
                        } else {
                            let scratch = Self::export_queue_scratch_path(output);
                            queue.pending_encode = Some(crate::export::PendingQueueEncode {
                                job_name: job.name.clone(),
                                scratch_wav: scratch.clone(),
                                final_path: destination.clone(),
                            });
                            scratch
                        };
                    (job, destination, bounce_destination, queued)
                }
                Err((code, message)) => {
                    queue.last_error = Some(message);
                    return serde_json::json!({
                        "ok": false,
                        "code": code,
                        "queued": queue.jobs.len()
                    })
                    .to_string();
                }
            }
        };
        // Same async machinery as the single-export path
        // (`queue_audio_export` → render worker): it re-validates the
        // destination and range, and the UI watches the bounce snapshot
        // for settle/cancel exactly like a single mix export. WAV jobs
        // map bit depth to the engine format selector numbering
        // (16→0, 24→3, 32→2) as before; non-WAV jobs always bounce
        // PCM16 scratch (format 0) because their writers consume
        // PCM16/float samples decoded from that scratch.
        let format = if matches!(job.codec, crate::export::Codec::WAV) {
            match job.bit_depth {
                24 => 3,
                32 => 2,
                _ => 0,
            }
        } else {
            0
        };
        match self.queue_audio_export(&bounce_destination, format, None, 0.0) {
            Ok(()) => {
                if let Ok(mut queue) = self.export_queue.lock() {
                    queue.last_error = None;
                }
                serde_json::json!({
                    "ok": true,
                    "started": true,
                    "name": job.name,
                    "codec": format!("{:?}", job.codec),
                    "destination": destination.to_string_lossy(),
                    "format": format,
                    "queued": queued
                })
                .to_string()
            }
            Err(error) => {
                let message = error.to_string();
                if let Ok(mut queue) = self.export_queue.lock() {
                    queue.pending_encode = None;
                    queue.last_error = Some(message.clone());
                }
                serde_json::json!({
                    "ok": false,
                    "code": "bounce_failed",
                    "error": message,
                    "name": job.name,
                    "queued": queued
                })
                .to_string()
            }
        }
    }
}
