/// Edge state for host-sync chase-start: whether the previous poll
/// already observed (and consumed) the process-global follower
/// chaseable (enabled + running + locked + external source). The
/// follower is process-global, so one process-wide flag is the
/// correct scope: auto-start fires only on the false→true edge,
/// never repeatedly against a locally stopped transport. Polls
/// update it only through `host_sync_poll_decision` below, so the
/// edge is consumed exactly when a poll observes an available
/// engine+position (or deliberately observes during preview) —
/// never by a poll that could not act.
static HOST_SYNC_WAS_CHASEABLE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Resolved inputs for one host-sync poll. Engine presence and the
/// transport-position computation are folded into one availability
/// flag because the poll may consume its chase edge only when both
/// succeeded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HostSyncPollInputs {
    timed_out: bool,
    preview: bool,
    chaseable: bool,
    engine_and_position_available: bool,
    playing: bool,
}

/// What one host-sync poll does, decided purely from
/// [`HostSyncPollInputs`] plus the previous edge state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostSyncPollAction {
    /// Stale lock expired outside preview: stop chase playback.
    StopOnTimeout,
    /// Playing: steady-state chase applies the position.
    ApplyPosition,
    /// Fresh edge: best-effort start, then apply the position once.
    ChaseStartOnce,
    /// Edge already consumed (local stop, or a driverless start
    /// that applied once): never fight the stopped transport.
    SuppressBeyondEdge,
    /// Observe only: update (or preserve) the edge, apply nothing.
    NoOp,
}

/// Pure poll decision: returns the action and the edge state to
/// store (`None` preserves the previous value). Round-23 S3
/// semantics:
///
/// - Timeout outside preview clears the edge and stops; timeout
///   during preview does neither — clearing there would turn a
///   post-preview relock into a fresh edge and auto-restart
///   against a local stop pressed during preview.
/// - Preview polls never apply, but still track the snapshot:
///   the stored edge becomes the current chaseable value, so a
///   lock acquired or lost during preview is neither lost nor
///   invented after preview ends.
/// - Unavailable engine/position preserves the edge (`None`):
///   the next poll with both available retries the same edge
///   instead of having it silently consumed.
/// - A fresh-edge start that does not take (driverless) still
///   stores `true` after its single apply: further polls while
///   stopped suppress rather than re-applying the playhead over
///   manual scrubbing. Once playing, the playing branch chases.
fn host_sync_poll_decision(
    inputs: HostSyncPollInputs,
    was_chaseable: bool,
) -> (HostSyncPollAction, Option<bool>) {
    if inputs.timed_out {
        if inputs.preview {
            return (HostSyncPollAction::NoOp, None);
        }
        return (HostSyncPollAction::StopOnTimeout, Some(false));
    }
    if inputs.preview {
        return (HostSyncPollAction::NoOp, Some(inputs.chaseable));
    }
    if !inputs.chaseable {
        return (HostSyncPollAction::NoOp, Some(false));
    }
    if !inputs.engine_and_position_available {
        return (HostSyncPollAction::NoOp, None);
    }
    if inputs.playing {
        return (HostSyncPollAction::ApplyPosition, Some(true));
    }
    if was_chaseable {
        return (HostSyncPollAction::SuppressBeyondEdge, Some(true));
    }
    (HostSyncPollAction::ChaseStartOnce, Some(true))
}

/// Monotonic microseconds on the since-boot epoch the MIDI hosts use
/// for feed timestamps (`CLOCK_MONOTONIC`, mirrored from
/// `linux_midi_host::monotonic_now_ns`), so
/// `host_poll_external_sync_timeout` comparisons are meaningful.
fn host_sync_monotonic_us() -> u64 {
    crate::sync_transport::host_monotonic_now_us()
}

/// Parses additive host-sync timecode preferences for the prefs-aware
/// configure route. Accepts either a flat fragment
/// (`{"project_fps":29,"auto_detect":false,"lock_frames":3}`; field
/// names are the `TimecodeLockPreferences` serialization names, with
/// `auto_detect` as a short alias) or a full `SyncProjectSettings`
/// JSON document, whose nested `timecode` object is used. A
/// top-level `mmc_device_id` (the full document's field, or the same
/// key on a flat fragment) is returned alongside; absent means the
/// broadcast id `0x7f`, the pre-filter accept-any behavior the legacy
/// route has always implied. Absent input and absent fields fall back
/// to [`TimecodeLockPreferences::host_auto_detect`] — the same values
/// the legacy protocol/source/enabled route has always implied,
/// except auto-detection, which is the round-20 host-follower fix:
/// the AUDIO card carries no project rate and `SyncProjectSettings`
/// is not stored by any production path, so the existing route has
/// no fps to thread and the host follower must adopt the wire rate.
/// Explicit preferences are honored verbatim (strict 30 + DF stays
/// honestly unlocked). Malformed JSON, wrong field types, and values
/// failing `TimecodeLockPreferences::validate` are errors; unknown
/// keys are ignored for forward compatibility.
fn parse_host_sync_preferences(
    preferences_json: Option<&str>,
) -> Result<(crate::sync_transport::TimecodeLockPreferences, u8), &'static str> {
    type Prefs = crate::sync_transport::TimecodeLockPreferences;
    let Some(raw) = preferences_json.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok((Prefs::host_auto_detect(), 0x7f));
    };
    if raw == "null" {
        return Ok((Prefs::host_auto_detect(), 0x7f));
    }
    let value: serde_json::Value = serde_json::from_str(raw).map_err(|_| "invalid")?;
    let object = value.as_object().ok_or("invalid")?;
    let fields = match object.get("timecode") {
        Some(nested) => nested.as_object().ok_or("invalid")?,
        None => object,
    };
    let mut prefs = Prefs::host_auto_detect();
    let uint_field = |name: &str| -> Result<Option<u64>, &'static str> {
        match fields.get(name) {
            None => Ok(None),
            Some(field) => field.as_u64().map(Some).ok_or("invalid"),
        }
    };
    if let Some(project_fps) = uint_field("project_fps")? {
        prefs.project_fps = u8::try_from(project_fps).map_err(|_| "invalid")?;
    }
    if let Some(lock_frames) = uint_field("lock_frames")? {
        prefs.lock_frames = u16::try_from(lock_frames).map_err(|_| "invalid")?;
    }
    if let Some(drop_out_frames) = uint_field("drop_out_frames")? {
        prefs.drop_out_frames = u16::try_from(drop_out_frames).map_err(|_| "invalid")?;
    }
    if let Some(inhibit_restart_ms) = uint_field("inhibit_restart_ms")? {
        prefs.inhibit_restart_ms = u32::try_from(inhibit_restart_ms).map_err(|_| "invalid")?;
    }
    for name in ["auto_detect_frame_rate", "auto_detect"] {
        if let Some(field) = fields.get(name) {
            prefs.auto_detect_frame_rate = field.as_bool().ok_or("invalid")?;
        }
    }
    let mmc_device_id = match object.get("mmc_device_id") {
        None => 0x7f,
        Some(field) => {
            let id = u8::try_from(field.as_u64().ok_or("invalid")?).map_err(|_| "invalid")?;
            if id > 0x7f {
                return Err("invalid");
            }
            id
        }
    };
    if prefs.validate() {
        Ok((prefs, mmc_device_id))
    } else {
        Err("invalid")
    }
}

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

    /// Settles the in-flight front job after its async bounce ends.
    /// `outcome` is `"completed"`, `"failed"`, or `"cancelled"`.
    ///
    /// Only the front job is removed, and only when its name matches the
    /// job the UI started — jobs carry no id, and a mismatch means the
    /// queue changed underneath the run, so nothing is dropped blindly.
    /// A failed or cancelled job is *dropped* (not requeued): retaining
    /// it would retry the same failing bounce on the next poll forever.
    /// Remaining jobs stay queued and `failed` records `last_error`
    /// (the supplied `error`, or a synthesized bounce-failure line).
    /// This is the one deliberate deviation from the sync executor's
    /// all-or-nothing transaction, which the CLI path keeps.
    ///
    /// Non-WAV jobs carry a `pending_encode` (scratch WAV + final codec
    /// path) stashed at start. A `completed` settle encodes the scratch
    /// to the final path (without holding the queue lock) before the
    /// job leaves the queue; an encode failure drops the job like a
    /// failed bounce and records `last_error` + `encode_failed`.
    /// Failed/cancelled settles delete the scratch best-effort.
    pub fn finish_export_queue_job_json(
        &self,
        job_name: &str,
        outcome: &str,
        error: Option<&str>,
    ) -> String {
        if !matches!(outcome, "completed" | "failed" | "cancelled") {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_export_outcome",
                "retryable": false
            })
            .to_string();
        }
        // Phase 1 (short lock): verify the front job and take its
        // pending encode, if any. Encoding never holds the lock.
        let (front_job, pending_encode, pending_cleanup) = {
            let Ok(mut queue) = self.export_queue.lock() else {
                return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
            };
            let Some(front) = queue.jobs.first() else {
                return serde_json::json!({
                    "ok": true,
                    "removed": false,
                    "outcome": outcome,
                    "queued": 0
                })
                .to_string();
            };
            if front.name != job_name {
                return serde_json::json!({
                    "ok": true,
                    "removed": false,
                    "outcome": outcome,
                    "queued": queue.jobs.len()
                })
                .to_string();
            }
            let front_job = front.clone();
            let taken = if queue
                .pending_encode
                .as_ref()
                .is_some_and(|pending| pending.job_name == job_name)
            {
                queue.pending_encode.take()
            } else {
                None
            };
            if outcome == "completed" {
                (front_job, taken, None)
            } else {
                (front_job, None, taken)
            }
        };
        if let Some(pending) = &pending_cleanup {
            let _ = std::fs::remove_file(&pending.scratch_wav);
        }
        if outcome == "completed" {
            if let Some(pending) = pending_encode {
                let result = Self::encode_export_queue_render(
                    &front_job,
                    &pending.scratch_wav,
                    &pending.final_path,
                );
                let _ = std::fs::remove_file(&pending.scratch_wav);
                let Ok(mut queue) = self.export_queue.lock() else {
                    return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
                };
                let removed = queue
                    .jobs
                    .first()
                    .is_some_and(|front| front.name == job_name);
                if !removed {
                    return serde_json::json!({
                        "ok": true,
                        "removed": false,
                        "outcome": outcome,
                        "queued": queue.jobs.len()
                    })
                    .to_string();
                }
                queue.jobs.remove(0);
                return match result {
                    Ok(loudness) => {
                        queue.last_error = None;
                        let mut document = serde_json::json!({
                            "ok": true,
                            "removed": true,
                            "outcome": outcome,
                            "queued": queue.jobs.len(),
                            "destination": pending.final_path.to_string_lossy(),
                            "encoded": true
                        });
                        // Batch 427: the encode's own loudness outcome
                        // rides the settle response — the poll captions
                        // from it directly (no scratch recompute).
                        if let Some(outcome) = loudness {
                            document["loudness"] =
                                Self::loudness_outcome_document(&outcome, front_job.lufs_target);
                        }
                        document.to_string()
                    }
                    Err(message) => {
                        let _ = std::fs::remove_file(&pending.final_path);
                        queue.last_error = Some(message.clone());
                        serde_json::json!({
                            "ok": true,
                            "removed": true,
                            "outcome": "failed",
                            "code": "encode_failed",
                            "error": message,
                            "encode_failed": true,
                            "queued": queue.jobs.len()
                        })
                        .to_string()
                    }
                };
            }
        }
        // Normal settle: WAV completion, or failed/cancelled.
        let Ok(mut queue) = self.export_queue.lock() else {
            return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
        };
        let removed = queue
            .jobs
            .first()
            .is_some_and(|front| front.name == job_name);
        if removed {
            queue.jobs.remove(0);
            match outcome {
                "failed" => {
                    queue.last_error = Some(
                        error
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("native bounce failed for {job_name}")),
                    );
                }
                _ => queue.last_error = None,
            }
        }
        serde_json::json!({
            "ok": true,
            "removed": removed,
            "outcome": outcome,
            "queued": queue.jobs.len()
        })
        .to_string()
    }

    /// Native editors need a processor that publishes a vendor UI. No node in the
    /// Rust plug-in chain does, so the open path declines and the parameter
    /// fallback stays the only editor surface — the same answers the deleted C++
    /// stubs gave, now decided where the chain itself lives.
    pub fn open_plugin_native_editor_json(&self, _track: u32, _plugin: u32, _parent: u64) -> String {
        if self.engine_opt().is_none() {
            return r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into();
        }
        r#"{"ok":false,"code":"native_editor_unavailable","retryable":false}"#.into()
    }

    pub fn close_plugin_native_editor_json(&self, track: u32, plugin: u32) -> String {
        let wrapper_closed = self
            .native_editor_sessions
            .lock()
            .is_ok_and(|sessions| sessions.session(track, plugin) != 0 && sessions.forget(track, plugin));
        serde_json::json!({"ok":wrapper_closed,"track":track,"plugin":plugin}).to_string()
    }

    /// Whether a host still holds an editor window for this insert. The registry
    /// is the whole answer now that no processor publishes a vendor UI to close.
    pub fn plugin_native_editor_embedded(&self, track: u32, plugin: u32) -> bool {
        self.native_editor_sessions
            .lock()
            .is_ok_and(|sessions| sessions.embedded(track, plugin))
    }

    pub fn reset_sandboxed_plugin(&self, track_id: u32, index: u32) -> bool {
        self.restart_sandboxed_plugin(track_id, index)
    }
    pub fn plugin_editor_capability_diagnostic_json(&self, track: u32, index: u32) -> String {
        let native_editor = false;
        let embedded = self.plugin_native_editor_embedded(track, index);
        // Detecting a vendor editor is not the same thing as embedding its
        // HWND/NSView.  Keep that distinction explicit so clients cannot
        // accidentally present the parameter fallback as a native editor.
        serde_json::json!({
            "ok": true,
            "native_editor": native_editor,
            "embedded": embedded,
            "embedding": if native_editor { "ui_thread_required" } else { "parameter_only" },
            "host_state": if embedded { "embedded" } else if native_editor { "available_not_embedded" } else { "parameter_fallback" },
        })
        .to_string()
    }
    pub fn plugin_parameter_snapshot_json(&self, track: u32, plugin: u32) -> String {
        let parameters: Vec<_> = self
            .get_plugin_parameter_controls(track, plugin)
            .into_iter()
            .take(2048)
            .map(|parameter| serde_json::json!({
                "id": parameter.id,
                "name": parameter.name,
                "read_only": parameter.read_only,
                "normalized": self.get_plugin_parameter(track, plugin, parameter.id),
            }))
            .collect();
        let native_editor = false;
        let embedded = self.plugin_native_editor_embedded(track, plugin);
        serde_json::json!({
            "ok": true,
            "parameters": parameters,
            "native_editor": native_editor,
            "embedded": embedded,
            "host_state": if embedded { "embedded" } else if native_editor { "available_not_embedded" } else { "parameter_fallback" },
        })
        .to_string()
    }
    pub fn pause_render(&self) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.pause_bounce())
    }
    pub fn resume_render(&self) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.resume_bounce())
    }
    pub fn capture_mix_snapshot_json(&self, name: &str) -> String {
        self.take_mix_snapshot_json(name, &self.control_snapshot_json())
    }
    pub fn mix_snapshot_catalog_json(&self) -> String {
        let names = self
            .mix_snapshots
            .lock()
            .map(|s| s.list_names())
            .unwrap_or_default();
        serde_json::json!({"ok":true,"snapshots":names}).to_string()
    }
    pub fn remove_mix_snapshot_json(&self, index: usize) -> String {
        let ok = self
            .mix_snapshots
            .lock()
            .ok()
            .and_then(|mut s| {
                s.snapshots
                    .get(index)
                    .map(|x| x.name.clone())
                    .map(|name| s.remove_snapshot(&name))
            })
            .unwrap_or(false);
        serde_json::json!({"ok":ok,"index":index}).to_string()
    }
    pub fn select_control_room_output(&self, index: u32) -> bool {
        self.select_control_room_speaker(index)
    }
    pub fn add_control_room_output(&self, name: &str) -> bool {
        self.add_control_room_speaker(name, 1.0)
    }
    pub fn set_control_room_reference_track(&self, path: Option<String>) -> bool {
        self.control_room
            .lock()
            .map(|mut state| state.set_reference_track(path))
            .unwrap_or(false)
    }
    pub fn set_control_room_reference_enabled(&self, enabled: bool) -> bool {
        self.control_room
            .lock()
            .map(|mut state| state.set_reference_enabled(enabled))
            .unwrap_or(false)
    }
    /// Diagnostic twin of the sibling loudness reads (`get_master_loudness`
    /// in the arrangement-scale pass-throughs): publishes the live master
    /// meter's integrated/short-term values plus the loudness range.
    ///
    /// The range is computed bridge-side in the master meter itself:
    /// every audio block folds its K-weighted mean energy (the live
    /// analysis engine's momentary stat, its only energy read) into a
    /// ~400ms window, and `hirari_master_meter_loudness_range` gates
    /// the last 3600 window energies with the same BS.1770/EBU R128
    /// math as the offline `LoudnessAnalyzerEngine::loudness_range_lu`.
    /// Until at least 8 windows (~3.2s of audio) have accumulated — or
    /// the programme is silence — `loudness_range_lu` stays
    /// present-but-null with source `master_meter_insufficient_history`
    /// rather than an invented number; the master card leaves its
    /// caption unchanged while it is null. A meter reset/prepare
    /// clears the ring with the rest of the meter state.
    ///
    /// `cumulative_true_peak_dbtp` (additive, round-21 P2#2) is the
    /// analysis engine's cumulative peak (`stats[3]`): the maximum
    /// sample peak in dBTP since the last meter reset/prepare,
    /// which resets with the same generation as integrated and
    /// short-term and never decays. It is deliberately distinct
    /// from the master meter's decayed per-block true peaks
    /// (`true_peak_l`/`true_peak_r`, ×0.999/block) behind the polled
    /// display state: those fall far below the programme peak
    /// after a pause, so the loudness-preset ceiling must be
    /// computed from this cumulative value, not from them. The
    /// value publishes verbatim while finite and in physical range
    /// (−100 dBTP is the engine's no-programme floor); anything
    /// else publishes null, and preset consumers refuse on null
    /// rather than guess a ceiling.
    ///
    /// `generation` (additive) is the master meter's
    /// cumulative-readings generation, read through
    /// `hirari_master_meter_generation_value`: 0 at meter creation
    /// and incremented by one on every meter reset — `prepare`
    /// routes through reset, so exactly once per prepare — and
    /// never by processing audio. The readings in this payload
    /// (integrated/short-term, cumulative peak, loudness range)
    /// accumulated only since the reset that produced the reported
    /// generation, so consumers can tell when they re-based. The
    /// field publishes the getter's value verbatim, or null when
    /// there is no live meter state to read it from.
    pub fn master_loudness_range_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into();
        };
        let unified = crate::get_unified_engine(engine);
        let meter = crate::engine_analysis_reads::master_meter_data(unified);
        let range = unsafe {
            crate::master_meter::hirari_master_meter_loudness_range(
                unified.meter_state() as *const std::ffi::c_void,
            )
        }
        .filter(|range| range.is_finite() && (0.0..=70.0).contains(range));
        let (loudness_range_lu, source) = match range {
            Some(range) => (serde_json::json!(range), "master_meter_live_lra_ring"),
            None => (serde_json::Value::Null, "master_meter_insufficient_history"),
        };
        // Cumulative peak from the same analysis stats the meter
        // reads above (`stats[3]`); `master_meter_data` discards
        // it, so read the stats array here (a null meter state
        // leaves the freshly-created sentinels, peak at the −100
        // floor). Published only while finite and in the same
        // physical range the UI parser accepts; otherwise null.
        let mut stats = [-70.0f32, -70.0, -70.0, -100.0];
        unsafe {
            crate::master_meter::hirari_master_meter_analysis_stats(
                unified.meter_state() as *const std::ffi::c_void,
                stats.as_mut_ptr(),
            )
        };
        let cumulative_true_peak_dbtp = stats[3];
        let cumulative_true_peak_dbtp = if cumulative_true_peak_dbtp.is_finite()
            && (-100.0..=60.0).contains(&cumulative_true_peak_dbtp)
        {
            serde_json::json!(cumulative_true_peak_dbtp)
        } else {
            serde_json::Value::Null
        };
        // Meter generation from the same live meter the range and
        // stats above were read from: the core accessor returns
        // `None` for a null meter state, published as null rather
        // than the FFI wrapper's `u64::MAX` sentinel so a missing
        // meter never masquerades as a reachable generation.
        let generation = unsafe {
            crate::master_meter::hirari_master_meter_generation_value(
                unified.meter_state() as *const std::ffi::c_void,
            )
        };
        let generation = match generation {
            Some(generation) => serde_json::json!(generation),
            None => serde_json::Value::Null,
        };
        serde_json::json!({
            "ok": true,
            "integrated_lufs": meter.integrated,
            "short_term_lufs": meter.short_term,
            "loudness_range_lu": loudness_range_lu,
            "cumulative_true_peak_dbtp": cumulative_true_peak_dbtp,
            "source": source,
            "generation": generation,
        })
        .to_string()
    }
    pub fn render_queue_status_json(&self) -> String {
        match self.bounce_snapshot() {
            Some(snapshot) => serde_json::json!({"ok":true,"state":snapshot.state,"progress":snapshot.progress,"progress_available":snapshot.progress_available}).to_string(),
            None => r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into(),
        }
    }
    pub fn midi_clock_status_json(&self) -> String {
        match self.engine_opt() {
            Some(engine) => serde_json::json!({"ok":true,"ticks":engine.midi_clock_ticks(),"last_tick":engine.midi_clock_last_tick(),"bpm":engine.midi_clock_rate()}).to_string(),
            None => r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into(),
        }
    }
    pub fn midi_clock_tick_json(&self, timestamp: u64, bpm: Option<f64>) -> String {
        let Some(engine) = self.engine_opt() else {
            return r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into();
        };
        if let Some(rate) = bpm.filter(|value| value.is_finite() && (20.0..=300.0).contains(value))
        {
            engine.set_midi_clock_rate(rate);
        }
        engine.midi_clock_tick(timestamp);
        let mut sync = self
            .external_sync
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        sync.clock_tick();
        serde_json::json!({"ok":true,"timestamp":timestamp,"ticks":engine.midi_clock_ticks(),"bpm":engine.midi_clock_rate(),"beat":sync.beat,"running":sync.running}).to_string()
    }
    pub fn external_sync_status_json(&self) -> String {
        let sync = self
            .external_sync
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        serde_json::json!({"ok":true,"enabled":sync.enabled,"protocol":format!("{:?}", sync.protocol),"source":format!("{:?}", sync.source),"running":sync.running,"beat":sync.beat,"timecode":sync.timecode}).to_string()
    }
    /// Legacy external-sync configure route (the AUDIO card passes
    /// protocol/source/enabled only). Routes to the host follower
    /// with host auto-detect preferences: no project rate is carried
    /// on this route, so the follower adopts the first valid wire
    /// rate (24/25/29/30) instead of rejecting non-30 streams.
    /// Production callers that persist sync settings should use
    /// [`Self::configure_external_sync_with_prefs_json`] (or the
    /// settings-document route below) so stored preferences —
    /// including a real `project_fps` and `mmc_device_id` — thread
    /// through instead of this auto-detect fallback.
    pub fn configure_external_sync_json(
        &self,
        protocol: &str,
        source: &str,
        enabled: bool,
    ) -> String {
        self.configure_external_sync_with_prefs_inner(
            protocol,
            source,
            enabled,
            crate::sync_transport::TimecodeLockPreferences::host_auto_detect(),
            0x7f,
        )
    }

    /// Preferences-aware variant of
    /// [`Self::configure_external_sync_json`]: `preferences_json` is
    /// parsed additively by `parse_host_sync_preferences` (flat
    /// fragment or a `SyncProjectSettings` document; `None`/absent
    /// fields = the legacy host auto-detect defaults above). Invalid
    /// preferences reject before either the per-core sync state or
    /// the host follower is touched. Explicit strict preferences
    /// (e.g. `project_fps: 30` with auto-detect off) keep their
    /// meaning: a mismatched stream stays honestly unlocked.
    pub fn configure_external_sync_with_prefs_json(
        &self,
        protocol: &str,
        source: &str,
        enabled: bool,
        preferences_json: Option<&str>,
    ) -> String {
        match parse_host_sync_preferences(preferences_json) {
            Ok((preferences, mmc_device_id)) => self.configure_external_sync_with_prefs_inner(
                protocol,
                source,
                enabled,
                preferences,
                mmc_device_id,
            ),
            Err(_) => r#"{"ok":false,"code":"invalid_sync_preferences","retryable":false}"#.into(),
        }
    }

    /// Settings-document configure route: parses a full
    /// `SyncProjectSettings` JSON document (the shape the AUDIO
    /// card persists in the shared UI preferences file and restores
    /// at startup) and routes its source/protocol/enabled, nested
    /// timecode preferences, and `mmc_device_id` to both the
    /// per-core sync state and the process-global host follower.
    /// A malformed or invalid document rejects with
    /// `invalid_sync_preferences` before either side is touched;
    /// absent/corrupt stored settings never reach this route (the
    /// caller falls back to the legacy auto-detect route).
    pub fn configure_external_sync_from_settings_json(&self, settings_json: &str) -> String {
        let settings = match crate::sync_transport::SyncProjectSettings::from_json(
            settings_json.trim(),
        ) {
            Ok(settings) => settings,
            Err(_) => {
                return r#"{"ok":false,"code":"invalid_sync_preferences","retryable":false}"#
                    .into()
            }
        };
        self.configure_external_sync_with_enums_inner(
            settings.source,
            settings.protocol,
            settings.enabled,
            settings.timecode,
            settings.mmc_device_id,
        )
    }

    fn configure_external_sync_with_prefs_inner(
        &self,
        protocol: &str,
        source: &str,
        enabled: bool,
        preferences: crate::sync_transport::TimecodeLockPreferences,
        mmc_device_id: u8,
    ) -> String {
        let protocol = match protocol.trim().to_ascii_lowercase().as_str() {
            "midi" | "midi_clock" | "midiclock" => crate::sync_transport::SyncProtocol::MidiClock,
            "mtc" => crate::sync_transport::SyncProtocol::Mtc,
            "ltc" => crate::sync_transport::SyncProtocol::Ltc,
            _ => return r#"{"ok":false,"code":"invalid_sync_protocol","retryable":false}"#.into(),
        };
        let source = match source.trim().to_ascii_lowercase().as_str() {
            "internal" => crate::sync_transport::SyncSource::Internal,
            value
                if value
                    .strip_prefix("midi:")
                    .and_then(|id| id.parse::<u32>().ok())
                    .is_some() =>
            {
                crate::sync_transport::SyncSource::MidiPort(
                    value
                        .strip_prefix("midi:")
                        .and_then(|id| id.parse().ok())
                        .unwrap_or(0),
                )
            }
            value
                if value
                    .strip_prefix("audio:")
                    .and_then(|id| id.parse::<u32>().ok())
                    .is_some() =>
            {
                crate::sync_transport::SyncSource::AudioDevice(
                    value
                        .strip_prefix("audio:")
                        .and_then(|id| id.parse().ok())
                        .unwrap_or(0),
                )
            }
            value
                if value
                    .strip_prefix("network:")
                    .and_then(|id| id.parse::<u16>().ok())
                    .is_some() =>
            {
                crate::sync_transport::SyncSource::Network(
                    value
                        .strip_prefix("network:")
                        .and_then(|id| id.parse().ok())
                        .unwrap_or(0),
                )
            }
            _ => return r#"{"ok":false,"code":"invalid_sync_source","retryable":false}"#.into(),
        };
        self.configure_external_sync_with_enums_inner(
            source,
            protocol,
            enabled,
            preferences,
            mmc_device_id,
        )
    }

    fn configure_external_sync_with_enums_inner(
        &self,
        source: crate::sync_transport::SyncSource,
        protocol: crate::sync_transport::SyncProtocol,
        enabled: bool,
        preferences: crate::sync_transport::TimecodeLockPreferences,
        mmc_device_id: u8,
    ) -> String {
        let mut sync = self
            .external_sync
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !source.validate()
            || (enabled
                && source == crate::sync_transport::SyncSource::Internal
                && protocol != crate::sync_transport::SyncProtocol::MidiClock)
        {
            return r#"{"ok":false,"code":"invalid_sync_configuration","retryable":false}"#.into();
        }
        sync.select_source(source);
        sync.configure(protocol, enabled);
        // Route the validated configuration to the process-global host
        // follower the device taps feed: enabling arms it with the same
        // parsed source/protocol enums, disabling resets it to the
        // disabled default so no stale lock or beat survives.
        if enabled {
            // Route the MMC device id this entry point resolved:
            // the stored `SyncProjectSettings` id on the settings /
            // prefs-aware routes, broadcast `0x7f` (accept-any, the
            // pre-filter behavior) on the legacy route that carries
            // no id. The lock preferences routed alongside are
            // likewise the resolved values: explicit stored prefs,
            // or host auto-detect on the legacy route.
            crate::sync_transport::configure_host_external_sync(
                source,
                protocol,
                true,
                mmc_device_id,
                preferences,
            );
        } else {
            crate::sync_transport::reset_host_external_sync();
        }
        // A fresh configuration starts a fresh chase edge: the next
        // locked+running observation may auto-start once.
        HOST_SYNC_WAS_CHASEABLE.store(false, std::sync::atomic::Ordering::SeqCst);
        serde_json::json!({"ok":true,"enabled":sync.enabled,"protocol":format!("{:?}", sync.protocol),"source":format!("{:?}", sync.source),"running":sync.running,"project_fps":preferences.project_fps,"auto_detect_frame_rate":preferences.auto_detect_frame_rate,"mmc_device_id":mmc_device_id}).to_string()
    }
    pub fn external_sync_mmc_json(&self, bytes: &[u8]) -> String {
        let Some(command) = crate::sync_transport::decode_mmc(bytes) else {
            return r#"{"ok":false,"code":"invalid_mmc_packet","retryable":false}"#.into();
        };
        let mut sync = self
            .external_sync
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !sync.apply_mmc(command) {
            return r#"{"ok":false,"code":"sync_disabled","retryable":false}"#.into();
        }
        if let Some(engine) = self.engine_opt() {
            match command {
                crate::sync_transport::MmcCommand::Stop
                | crate::sync_transport::MmcCommand::RecordPunchOut => {
                    let _ = crate::engine_transport::try_set_playing(engine, engine.get_core(), false);
                }
                crate::sync_transport::MmcCommand::Play
                | crate::sync_transport::MmcCommand::DeferredPlay
                | crate::sync_transport::MmcCommand::RecordPunchIn
                | crate::sync_transport::MmcCommand::FastForward
                | crate::sync_transport::MmcCommand::Rewind => {
                    let rate = engine.get_sample_rate();
                    let bpm = engine.get_tempo();
                    if rate.is_finite() && bpm.is_finite() && rate > 0.0 && bpm > 0.0 {
                        let samples = (sync.beat * rate * 60.0 / f64::from(bpm)).round();
                        if samples.is_finite() && samples >= 0.0 {
                            engine.set_playhead(samples.min(u64::MAX as f64) as u64);
                        }
                    }
                    let _ = crate::engine_transport::try_set_playing(engine, engine.get_core(), true);
                }
            }
        }
        serde_json::json!({"ok":true,"operation":"mmc","running":sync.running,"beat":sync.beat})
            .to_string()
    }
    pub fn external_sync_mtc_json(&self, h: u8, m: u8, s: u8, f: u8, fps: u8) -> String {
        let timecode = crate::sync_transport::Timecode {
            hours: h,
            minutes: m,
            seconds: s,
            frames: f,
            fps,
        };
        let mut sync = self
            .external_sync
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if sync.set_timecode(timecode).is_err() {
            return r#"{"ok":false,"code":"invalid_mtc_timecode","retryable":false}"#.into();
        }
        if let Some(engine) = self.engine_opt() {
            let rate = engine.get_sample_rate();
            if rate.is_finite() && rate > 0.0 {
                // `frame_index()` is DF-corrected for fps=29, so the
                // divisor must be the true playback rate
                // (30000/1001), not the nominal label rate 29 —
                // dividing by 29 placed the playhead ~+3.3% late
                // (round-21 P2#4). `effective_frame_rate()` returns
                // `fps` unchanged for every non-drop rate, matching
                // the follower paths.
                let samples = (timecode.frame_index() as f64 * rate
                    / timecode.effective_frame_rate())
                    .round();
                if samples.is_finite() && samples >= 0.0 {
                    engine.set_playhead(samples.min(u64::MAX as f64) as u64);
                }
            }
            let _ = crate::engine_transport::try_set_playing(engine, engine.get_core(), sync.running);
        }
        serde_json::json!({"ok":true,"operation":"mtc","running":sync.running,"timecode":timecode})
            .to_string()
    }

    /// Polls the process-global host external-sync follower and chases
    /// its position onto the engine playhead, mirroring the manual
    /// MMC/MTC boundaries above. Delegates to the follower's own
    /// `transport_position` gate/conversion via
    /// `host_transport_position` (enabled + running + locked, engine
    /// tempo read-only — never written). Round-19 D-S1 gating:
    /// first expires a stale lock via `host_poll_external_sync_timeout`
    /// (master vanished without Stop) and stops chase playback;
    /// never chases an Internal source; auto-starts playback only on
    /// the not-chaseable→chaseable edge, so a transport the user
    /// stopped locally is never fought by later polls.
    ///
    /// Edge-state rules (round-23 S3, decided by
    /// `host_sync_poll_decision`): the edge is consumed only once
    /// the engine and a transport position are both available, so
    /// a momentarily absent engine/position loses nothing; a
    /// driverless fresh edge applies its position once and then
    /// suppresses while stopped, so manual scrubbing is not fought
    /// poll after poll; preview polls apply nothing but still track
    /// the snapshot chaseable value, and a timeout landing during
    /// preview neither stops the engine nor clears the edge, so a
    /// local stop pressed during preview is not auto-restarted
    /// after preview ends. Returns true when a position was applied.
    pub fn apply_host_external_sync_poll(&self) -> bool {
        use std::sync::atomic::Ordering;
        let preview = self.recording_preview_active();
        // Expire stale locks first; feed timestamps and this reading
        // share the hosts' monotonic since-boot epoch.
        let timed_out =
            crate::sync_transport::host_poll_external_sync_timeout(host_sync_monotonic_us());
        let snapshot = crate::sync_transport::host_external_sync_snapshot();
        let chaseable = snapshot.enabled
            && snapshot.running
            && snapshot.locked
            && snapshot.source != crate::sync_transport::SyncSource::Internal;
        // Resolve engine + position before the decision may consume
        // the edge: a poll where either is unavailable must leave
        // the edge untouched for the next poll.
        let mut resolved: Option<(&crate::AudioEngine, u64)> = None;
        let mut playing = false;
        if chaseable && !timed_out && !preview {
            if let Some(engine) = self.engine_opt() {
                if let Some(position) = crate::sync_transport::host_transport_position(
                    engine.get_sample_rate(),
                    f64::from(engine.get_tempo()),
                ) {
                    playing = engine.is_playing();
                    resolved = Some((engine, position.samples));
                }
            }
        }
        let was_chaseable = HOST_SYNC_WAS_CHASEABLE.load(Ordering::SeqCst);
        let (action, new_was) = host_sync_poll_decision(
            HostSyncPollInputs {
                timed_out,
                preview,
                chaseable,
                engine_and_position_available: resolved.is_some(),
                playing,
            },
            was_chaseable,
        );
        if let Some(was) = new_was {
            HOST_SYNC_WAS_CHASEABLE.store(was, Ordering::SeqCst);
        }
        match action {
            HostSyncPollAction::StopOnTimeout => {
                if let Some(engine) = self.engine_opt() {
                    if engine.is_playing() {
                        let _ = crate::engine_transport::try_set_playing(
                            engine,
                            engine.get_core(),
                            false,
                        );
                    }
                }
                false
            }
            HostSyncPollAction::ApplyPosition => match resolved {
                Some((engine, samples)) => {
                    engine.set_playhead(samples);
                    true
                }
                None => false,
            },
            // Fresh lock edge: chase-start like the MMC Play boundary,
            // best effort, gated inside on the audio driver running.
            // The position applies once regardless of start success;
            // the decision already stored the edge, so a failed
            // (driverless) start suppresses later stopped polls
            // instead of re-applying over manual scrubbing. Once
            // playing, the steady-state branch above keeps chasing.
            HostSyncPollAction::ChaseStartOnce => match resolved {
                Some((engine, samples)) => {
                    let _ = crate::engine_transport::try_set_playing(
                        engine,
                        engine.get_core(),
                        true,
                    );
                    engine.set_playhead(samples);
                    true
                }
                None => false,
            },
            HostSyncPollAction::SuppressBeyondEdge | HostSyncPollAction::NoOp => false,
        }
    }
    pub fn export_midi_file(&self, path: &str) -> Result<usize, String> {
        let notes = self
            .scheduled_midi_notes
            .lock()
            .map_err(|_| "MIDI note state unavailable".to_owned())?
            .clone();
        let controllers = self
            .clip_controller_events
            .lock()
            .map_err(|_| "MIDI controller state unavailable".to_owned())?
            .clone();
        let Some(engine) = self.engine_opt() else {
            return Err("audio engine unavailable".into());
        };
        let packed_tempo = self.tempo_read_events();
        if !packed_tempo.len().is_multiple_of(3) {
            return Err("native tempo map is malformed".into());
        }
        let mut tempo_map = packed_tempo
            .as_chunks::<3>()
            .0
            .iter()
            .map(|event| crate::project_contracts::TempoEventContract {
                beat: event[0],
                bpm: event[1],
                ramp: event[2] != 0.0,
            })
            .collect::<Vec<_>>();
        if tempo_map.is_empty() {
            tempo_map.push(crate::project_contracts::TempoEventContract {
                beat: 0.0,
                bpm: f64::from(engine.get_tempo()),
                ramp: false,
            });
        }
        let packed_time_signatures = self.tempo_read_signatures();
        if !packed_time_signatures.len().is_multiple_of(3) {
            return Err("native time signature map is malformed".into());
        }
        let mut time_signature_map = Vec::new();
        for event in packed_time_signatures.as_chunks::<3>().0 {
            if !event[0].is_finite()
                || !event[1].is_finite()
                || !event[2].is_finite()
                || event[1].fract() != 0.0
                || event[2].fract() != 0.0
                || event[1] < 0.0
                || event[2] < 0.0
            {
                return Err("native time signature map is invalid".into());
            }
            let time_signature = crate::project_contracts::TimeSignatureEventContract {
                beat: event[0],
                numerator: u8::try_from(event[1] as u64)
                    .map_err(|_| "native time signature numerator is out of range")?,
                denominator: u8::try_from(event[2] as u64)
                    .map_err(|_| "native time signature denominator is out of range")?,
            };
            time_signature
                .validate()
                .map_err(|error| error.to_string())?;
            time_signature_map.push(time_signature);
        }
        let mut positioned = Vec::with_capacity(notes.len());
        for note in notes {
            let end_sample = note
                .start_sample
                .checked_add(note.length_samples)
                .ok_or_else(|| "MIDI note end overflows".to_owned())?;
            positioned.push(crate::midi_file::MidiExportNote {
                start_beat: engine.samples_to_beats(note.start_sample),
                end_beat: engine.samples_to_beats(end_sample),
                note,
            });
        }
        // Clip-controller lanes are channel-less storage (the SMF
        // importer merges channels per kind), so events export on
        // channel 0 and re-import onto the same lanes.
        let positioned_controllers = controllers
            .iter()
            .map(|event| crate::midi_file::MidiExportController {
                start_beat: engine.samples_to_beats(event.sample),
                channel: 0,
                event: event.clone(),
            })
            .collect::<Vec<_>>();
        crate::midi_file::write_standard_midi_with_maps_and_controllers(
            std::path::Path::new(path),
            &positioned,
            &positioned_controllers,
            &tempo_map,
            &time_signature_map,
        )
    }
    pub fn set_midi_note_vibrato_rate_without_undo(
        &self,
        track: u32,
        pitch: u8,
        start: u64,
        rate: u16,
    ) -> bool {
        self.set_midi_note_vibrato_rate_for_region_without_undo(track, 0, pitch, start, rate)
    }

    pub fn set_midi_note_vibrato_rate_for_region_without_undo(
        &self,
        track: u32,
        region_id: u32,
        pitch: u8,
        start: u64,
        rate: u16,
    ) -> bool {
        if track == 0 || !(500..=20_000).contains(&rate) {
            return false;
        }
        let Ok(mut _pending) = self.midi_note_transaction_before.lock() else {
            return false;
        };
        let Ok(mut notes) = self.scheduled_midi_notes.lock() else {
            return false;
        };
        let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
            return false;
        };
        let Ok(_history) = self.midi_lyric_history.lock() else {
            return false;
        };
        let _gate = crate::midi_note_edit::MidiEditGateGuard::lock();
        let Some(note) = notes.iter_mut().find(|note| {
            note.track_id == track
                && note.region_id == region_id
                && note.pitch == pitch
                && note.start_sample == start
        }) else {
            return false;
        };
        note.vibrato_rate_millihz = rate;
        rates.insert((track, region_id, pitch, start), rate);
        true
    }
}

#[cfg(test)]
mod export_queue_async_tests {
    use super::*;
    use std::path::PathBuf;

    fn queue_dir() -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder =
            std::env::temp_dir().join(format!("hirari-export-queue-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        folder
    }

    fn job(name: &str, codec: &str) -> String {
        job_with_bitrate(name, codec, 0)
    }

    fn job_with_bitrate(name: &str, codec: &str, bitrate_kbps: u16) -> String {
        serde_json::json!({
            "name": name,
            "codec": codec,
            "bit_depth": 16,
            "sample_rate": 48000,
            "normalize": false,
            "lufs_target": -23.0,
            "bitrate_kbps": bitrate_kbps,
        })
        .to_string()
    }

    fn enqueue_with_bitrate(core: &HirariCore, name: &str, codec: &str, bitrate_kbps: u16) {
        let response: serde_json::Value = serde_json::from_str(
            &core.enqueue_export_job_json(&job_with_bitrate(name, codec, bitrate_kbps)),
        )
        .unwrap();
        assert_eq!(response["ok"], true, "enqueue {name}: {response}");
    }

    fn wait_for_bounce_done(core: &HirariCore) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !core
            .get_bounce_status()
            .is_some_and(|(state, _)| state == 3)
        {
            assert!(std::time::Instant::now() < deadline, "bounce never completed");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn decode_file(path: &std::path::Path) -> (Vec<f32>, f64, u32) {
        let (samples, rate, channels, _) =
            crate::preview_audio_runtime::decode_audio_channels(path)
                .unwrap_or_else(|error| panic!("decode {}: {error}", path.display()));
        (samples, rate, channels)
    }

    fn enqueue(core: &HirariCore, name: &str, codec: &str) {
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job(name, codec))).unwrap();
        assert_eq!(response["ok"], true, "enqueue {name}: {response}");
    }

    fn queued_names(core: &HirariCore) -> Vec<String> {
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        snapshot["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|job| job["name"].as_str().unwrap().to_owned())
            .collect()
    }

    /// A one-beat instrument region so the async bounce has a real,
    /// non-empty project to render (mirrors the UI queue test setup).
    fn core_with_project() -> HirariCore {
        let core = HirariCore::new_offline().unwrap();
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(1.0);
        core.set_midi_note(track, 60, 100, start, length);
        core
    }

    #[test]
    fn export_queue_start_next_on_empty_queue_starts_nothing() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        assert_eq!(response["ok"], true);
        assert_eq!(response["started"], false);
        assert_eq!(response["queued"], 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_start_next_peeks_and_suffixes_collisions() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        // Pre-existing render forces the `_2` collision suffix (the
        // destination is the sanitized form of the job name).
        std::fs::write(dir.join("queue_a.wav"), b"existing").unwrap();
        enqueue(&core, "queue a", "WAV");
        enqueue(&core, "second", "WAV");
        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        assert_eq!(response["ok"], true, "start: {response}");
        assert_eq!(response["started"], true);
        assert_eq!(response["name"], "queue a");
        assert!(
            response["destination"]
                .as_str()
                .unwrap()
                .ends_with("queue_a_2.wav"),
            "sanitized collision destination: {response}"
        );
        // Peeked, not popped: both jobs are still queued while the
        // bounce is in flight.
        assert_eq!(response["queued"], 2);
        assert_eq!(queued_names(&core), ["queue a", "second"]);
        // Let the worker finish so its session is idle for drop, then
        // confirm: exactly the front job leaves the queue.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !core
            .get_bounce_status()
            .is_some_and(|(state, _)| state == 3)
        {
            assert!(std::time::Instant::now() < deadline, "bounce never completed");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let settled: serde_json::Value =
            serde_json::from_str(&core.finish_export_queue_job_json("queue a", "completed", None))
                .unwrap();
        assert_eq!(settled["removed"], true);
        assert_eq!(queued_names(&core), ["second"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_finish_failed_and_cancelled_drop_only_the_front_job() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        enqueue(&core, "first", "WAV");
        enqueue(&core, "second", "WAV");
        enqueue(&core, "third", "WAV");

        // A mismatched name removes nothing (the queue changed under
        // the run, or the UI settled a stale job).
        let settled: serde_json::Value = serde_json::from_str(
            &core.finish_export_queue_job_json("second", "completed", None),
        )
        .unwrap();
        assert_eq!(settled["removed"], false);
        assert_eq!(queued_names(&core), ["first", "second", "third"]);

        // Failed: front dropped, error recorded, rest intact.
        let settled: serde_json::Value = serde_json::from_str(
            &core.finish_export_queue_job_json("first", "failed", Some("boom")),
        )
        .unwrap();
        assert_eq!(settled["removed"], true);
        assert_eq!(queued_names(&core), ["second", "third"]);
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        assert_eq!(snapshot["last_error"], "boom");

        // Cancelled: front dropped, error cleared, rest intact.
        let settled: serde_json::Value = serde_json::from_str(
            &core.finish_export_queue_job_json("second", "cancelled", None),
        )
        .unwrap();
        assert_eq!(settled["removed"], true);
        assert_eq!(queued_names(&core), ["third"]);
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        assert!(snapshot["last_error"].is_null(), "snapshot: {snapshot}");

        // Unknown outcome is rejected without touching the queue.
        let settled: serde_json::Value =
            serde_json::from_str(&core.finish_export_queue_job_json("third", "exploded", None))
                .unwrap();
        assert_eq!(settled["ok"], false);
        assert_eq!(queued_names(&core), ["third"]);
    }

    #[test]
    fn export_queue_ffmpeg_gate_decision_names_ffmpeg_only_when_absent() {
        use crate::export::Codec;
        // WAV and AIFF never need ffmpeg.
        assert!(HirariCore::export_queue_ffmpeg_gate(&Codec::WAV, false).is_none());
        assert!(HirariCore::export_queue_ffmpeg_gate(&Codec::AIFF, false).is_none());
        // FLAC/MP3/AAC gate only when ffmpeg is absent, and the
        // message names ffmpeg (never a silent WAV fallback).
        for codec in [Codec::FLAC, Codec::MP3, Codec::AAC] {
            assert!(HirariCore::export_queue_ffmpeg_gate(&codec, true).is_none());
            let (code, message) = HirariCore::export_queue_ffmpeg_gate(&codec, false)
                .expect("absent ffmpeg must gate ffmpeg-backed codecs");
            assert_eq!(code, "ffmpeg_unavailable");
            assert!(message.contains("ffmpeg"), "message must name ffmpeg: {message}");
        }
    }

    #[test]
    fn encode_single_export_encodes_flac_and_consumes_scratch() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        // Gate diagnostic: WAV never gates; FLAC gates only without ffmpeg.
        let wav_gate: serde_json::Value =
            serde_json::from_str(&core.export_ffmpeg_gate_json("WAV")).unwrap();
        assert_eq!(wav_gate["ok"], true, "wav gate: {wav_gate}");
        let bad_gate: serde_json::Value =
            serde_json::from_str(&core.export_ffmpeg_gate_json("OGG")).unwrap();
        assert_eq!(bad_gate["code"], "invalid_export_codec");
        // Scratch render: 1s stereo sine at 48kHz as PCM16 WAV.
        let scratch = dir.join("scratch.wav");
        let samples: Vec<f32> = (0..48_000)
            .flat_map(|i| {
                let v = 0.25
                    * ((2.0 * std::f32::consts::PI * 440.0 * i as f32) / 48_000.0).sin();
                [v, v]
            })
            .collect();
        crate::export::write_wav_pcm16(&scratch, &samples, 48_000, 2).unwrap();
        let target = dir.join("single.flac");
        let response: serde_json::Value = serde_json::from_str(
            &core.encode_single_export_json(
                "FLAC",
                0,
                &scratch.to_string_lossy(),
                &target.to_string_lossy(),
            ),
        )
        .unwrap();
        if HirariCore::export_queue_ffmpeg_available() {
            assert_eq!(response["ok"], true, "encode: {response}");
            assert_eq!(&std::fs::read(&target).unwrap()[0..4], b"fLaC");
            let (decoded, rate, channels) = decode_file(&target);
            assert!(!decoded.is_empty() && rate == 48_000.0 && channels == 2);
            assert!(!scratch.exists(), "scratch must be consumed on success");
        } else {
            assert_eq!(response["code"], "ffmpeg_unavailable");
            assert!(!target.exists());
            assert!(!scratch.exists(), "scratch must be consumed on gate failure");
        }
        // WAV never reaches the encoder.
        let wav_response: serde_json::Value = serde_json::from_str(
            &core.encode_single_export_json(
                "WAV",
                0,
                &scratch.to_string_lossy(),
                &target.to_string_lossy(),
            ),
        )
        .unwrap();
        assert_eq!(wav_response["code"], "invalid_export_codec");
    }

    #[test]
    fn encode_single_export_encodes_aiff_and_aac_and_consumes_scratch() {
        // Batch 564: the single-export AIFF (native writer) and
        // AAC (ffmpeg) paths round-trip like the FLAC path
        // pinned above: header structure, decodability, and
        // scratch consumption on both success and gate failure.
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        let write_scratch = |dir: &std::path::Path| {
            let scratch = dir.join("scratch.wav");
            let samples: Vec<f32> = (0..48_000)
                .flat_map(|i| {
                    let v = 0.25
                        * ((2.0 * std::f32::consts::PI * 440.0 * i as f32) / 48_000.0).sin();
                    [v, v]
                })
                .collect();
            crate::export::write_wav_pcm16(&scratch, &samples, 48_000, 2).unwrap();
            scratch
        };

        // AIFF: native writer, never ffmpeg-gated. Structural
        // header checks (the shared decode helper misprobes
        // this writer's AIFF as RIFF, as in the queue test).
        let scratch = write_scratch(&dir);
        let target = dir.join("single.aiff");
        let response: serde_json::Value = serde_json::from_str(
            &core.encode_single_export_json(
                "AIFF",
                0,
                &scratch.to_string_lossy(),
                &target.to_string_lossy(),
            ),
        )
        .unwrap();
        assert_eq!(response["ok"], true, "AIFF encode: {response}");
        let bytes = std::fs::read(&target).unwrap();
        assert_eq!(&bytes[0..4], b"FORM");
        assert_eq!(&bytes[8..12], b"AIFF");
        assert_eq!(&bytes[12..16], b"COMM");
        assert_eq!(u16::from_be_bytes([bytes[20], bytes[21]]), 2);
        assert_eq!(u16::from_be_bytes([bytes[26], bytes[27]]), 16);
        assert!(!scratch.exists(), "scratch must be consumed on success");

        // AAC: ffmpeg-backed; gates explicitly when absent.
        let scratch = write_scratch(&dir);
        let target = dir.join("single.m4a");
        let response: serde_json::Value = serde_json::from_str(
            &core.encode_single_export_json(
                "AAC",
                256,
                &scratch.to_string_lossy(),
                &target.to_string_lossy(),
            ),
        )
        .unwrap();
        if HirariCore::export_queue_ffmpeg_available() {
            assert_eq!(response["ok"], true, "AAC encode: {response}");
            let bytes = std::fs::read(&target).unwrap();
            assert_eq!(&bytes[4..8], b"ftyp");
            let (decoded, rate, channels) = decode_file(&target);
            assert!(!decoded.is_empty() && rate == 48_000.0 && channels == 2);
            assert!(!scratch.exists(), "scratch must be consumed on success");
        } else {
            assert_eq!(response["code"], "ffmpeg_unavailable");
            assert!(!target.exists());
            assert!(!scratch.exists(), "scratch must be consumed on gate failure");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_start_next_rejects_bad_directory_and_gates_flac_without_ffmpeg() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        enqueue(&core, "lossy-ish", "FLAC");

        let missing = dir.join("missing");
        let response: serde_json::Value = serde_json::from_str(
            &core.start_next_export_queue_job_json(&missing.to_string_lossy()),
        )
        .unwrap();
        assert_eq!(response["ok"], false);
        assert_eq!(response["code"], "invalid_export_directory");

        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        if HirariCore::export_queue_ffmpeg_available() {
            // ffmpeg present: the FLAC job starts on the bounce worker
            // with a .flac destination (bounce itself goes to scratch).
            assert_eq!(response["ok"], true, "start: {response}");
            assert_eq!(response["started"], true);
            assert!(
                response["destination"]
                    .as_str()
                    .unwrap()
                    .ends_with(".flac"),
                "FLAC destination: {response}"
            );
            assert_eq!(queued_names(&core), ["lossy-ish"]);
            wait_for_bounce_done(&core);
            let settled: serde_json::Value =
                serde_json::from_str(&core.finish_export_queue_job_json("lossy-ish", "completed", None))
                    .unwrap();
            assert_eq!(settled["removed"], true, "settled: {settled}");
            assert_eq!(settled["encoded"], true);
            let produced = dir.join("lossy-ish.flac");
            assert_eq!(&std::fs::read(&produced).unwrap()[0..4], b"fLaC");
            let (samples, rate, channels) = decode_file(&produced);
            assert!(!samples.is_empty() && rate > 0.0 && channels >= 1);
            // Scratch WAV is gone: only the published FLAC remains.
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        } else {
            assert_eq!(response["ok"], false);
            assert_eq!(response["code"], "ffmpeg_unavailable");
            assert!(
                response["error"].as_str().unwrap().contains("ffmpeg"),
                "gate feedback must name ffmpeg: {response}"
            );
            // Pre-start validation keeps the job queued and stamps the error.
            assert_eq!(queued_names(&core), ["lossy-ish"]);
            let snapshot: serde_json::Value =
                serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
            assert!(
                snapshot["last_error"].as_str().unwrap().contains("ffmpeg"),
                "last_error must name ffmpeg: {snapshot}"
            );
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_async_aiff_job_encodes_to_aiff_file() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        enqueue(&core, "aiff mix", "AIFF");

        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        assert_eq!(response["ok"], true, "start: {response}");
        assert_eq!(response["started"], true);
        assert!(
            response["destination"]
                .as_str()
                .unwrap()
                .ends_with("aiff_mix.aiff"),
            "AIFF destination: {response}"
        );
        wait_for_bounce_done(&core);
        let settled: serde_json::Value =
            serde_json::from_str(&core.finish_export_queue_job_json("aiff mix", "completed", None))
                .unwrap();
        assert_eq!(settled["removed"], true, "settled: {settled}");
        assert_eq!(settled["encoded"], true);
        let produced = dir.join("aiff_mix.aiff");
        let bytes = std::fs::read(&produced).unwrap();
        assert_eq!(&bytes[0..4], b"FORM");
        assert_eq!(&bytes[8..12], b"AIFF");
        assert_eq!(&bytes[12..16], b"COMM");
        // PCM16 stereo COMM + an SSND chunk carrying the render. (The
        // shared symphonia decode helper misprobes this writer's AIFF
        // as RIFF; ffprobe reads the same file fine, so structural
        // header checks are the assertion here.)
        assert_eq!(u16::from_be_bytes([bytes[20], bytes[21]]), 2);
        assert_eq!(u16::from_be_bytes([bytes[26], bytes[27]]), 16);
        let ssnd = bytes.windows(4).position(|chunk| chunk == b"SSND").unwrap();
        assert!(bytes.len() > ssnd + 16, "SSND must carry samples");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_async_mp3_job_encodes_to_mp3_file() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        enqueue_with_bitrate(&core, "mp3 mix", "MP3", 320);

        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        if !HirariCore::export_queue_ffmpeg_available() {
            assert_eq!(response["ok"], false);
            assert_eq!(response["code"], "ffmpeg_unavailable");
            assert_eq!(queued_names(&core), ["mp3 mix"]);
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        assert_eq!(response["ok"], true, "start: {response}");
        assert!(
            response["destination"]
                .as_str()
                .unwrap()
                .ends_with("mp3_mix.mp3"),
            "MP3 destination: {response}"
        );
        wait_for_bounce_done(&core);
        let settled: serde_json::Value =
            serde_json::from_str(&core.finish_export_queue_job_json("mp3 mix", "completed", None))
                .unwrap();
        assert_eq!(settled["removed"], true, "settled: {settled}");
        let produced = dir.join("mp3_mix.mp3");
        let bytes = std::fs::read(&produced).unwrap();
        assert!(bytes.len() > 100, "MP3 must contain encoded frames");
        let (samples, rate, channels) = decode_file(&produced);
        assert!(!samples.is_empty() && rate > 0.0 && channels >= 1);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_sync_mp3_normalize_records_loudness_outcome() {
        // Batch 441: the synchronous executor used to discard the
        // encode's loudness outcome; it now records it per job in
        // the response's `loudness` array (batch 427 document
        // shape), so CLI consumers can honest-caption.
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        if !HirariCore::export_queue_ffmpeg_available() {
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        let job = crate::export::ExportJob {
            name: "mp3 norm".to_owned(),
            codec: crate::export::Codec::MP3,
            bit_depth: 16,
            sample_rate: 48_000,
            normalize: true,
            lufs_target: -18.0,
            bitrate_kbps: 192,
        };
        core.enqueue_export_job_json(&serde_json::to_string(&job).unwrap());
        let response: serde_json::Value =
            serde_json::from_str(&core.execute_export_queue_json(&dir.to_string_lossy())).unwrap();
        assert_eq!(response["ok"], true, "execute: {response}");
        let loudness = response["loudness"].as_array().expect("loudness array");
        assert_eq!(loudness.len(), 1, "normalized job must record: {response}");
        assert_eq!(loudness[0]["name"], "mp3 norm");
        let doc = &loudness[0]["loudness"];
        assert!(doc["applied_db"].is_number(), "applied_db: {doc}");
        assert_eq!(doc["target_lufs"], -18.0);
        assert!(doc["ceiling_dbtp"].is_number());
        assert!(dir.join("mp3_norm.mp3").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_sync_aac_and_flac_jobs_encode_with_codec_extensions() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        enqueue_with_bitrate(&core, "aac mix", "AAC", 256);

        let response: serde_json::Value =
            serde_json::from_str(&core.execute_export_queue_json(&dir.to_string_lossy())).unwrap();
        if !HirariCore::export_queue_ffmpeg_available() {
            assert_eq!(response["ok"], false, "sync: {response}");
            assert_eq!(response["code"], "ffmpeg_unavailable");
            assert!(response["error"].as_str().unwrap().contains("ffmpeg"));
            // Sync executor stays transactional: nothing drained.
            assert_eq!(queued_names(&core), ["aac mix"]);
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        assert_eq!(response["ok"], true, "sync: {response}");
        let completed = response["completed"].as_array().unwrap();
        assert_eq!(completed.len(), 1);
        assert!(
            completed[0].as_str().unwrap().ends_with("aac_mix.m4a"),
            "AAC completion path: {response}"
        );
        let produced = dir.join("aac_mix.m4a");
        let bytes = std::fs::read(&produced).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
        let (samples, rate, channels) = decode_file(&produced);
        assert!(!samples.is_empty() && rate > 0.0 && channels >= 1);
        assert!(queued_names(&core).is_empty());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_old_job_json_without_bitrate_defaults_and_lossy_rejects() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        // Legacy WAV job JSON (no bitrate_kbps) still enqueues.
        enqueue(&core, "legacy wav", "WAV");
        // MP3 with no bitrate (defaults to 0) is rejected at enqueue.
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job("legacy mp3", "MP3"))).unwrap();
        assert_eq!(response["ok"], false, "MP3 without bitrate: {response}");
        assert_eq!(queued_names(&core), ["legacy wav"]);
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        assert_eq!(snapshot["jobs"][0]["bitrate_kbps"], 0);
    }
}

#[cfg(test)]
mod loudness_range_diagnostic_tests {
    use super::*;

    #[test]
    fn master_loudness_range_reports_live_meter_without_inventing_a_range() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().unwrap();
        let response: serde_json::Value =
            serde_json::from_str(&core.master_loudness_range_json()).unwrap();
        assert_eq!(response["ok"], true, "response: {response}");
        // No audio has reached the live meter yet, so its LRA ring is
        // empty: the field stays present-but-null instead of
        // fabricating a number the UI would present as real.
        assert!(response["loudness_range_lu"].is_null(), "response: {response}");
        assert_eq!(response["source"], "master_meter_insufficient_history");
        assert!(response["integrated_lufs"].as_f64().is_some());
        assert!(response["short_term_lufs"].as_f64().is_some());
        // Cumulative peak publishes the engine's no-programme floor
        // before any audio (present, not absent/null).
        assert_eq!(response["cumulative_true_peak_dbtp"], -100.0, "response: {response}");
        // Generation publishes alongside the readings even before
        // any audio: the live meter exists, so it is a number, not
        // absent/null.
        assert!(response["generation"].as_u64().is_some(), "response: {response}");
    }

    #[test]
    fn master_loudness_range_publishes_after_audio_reaches_the_live_meter() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().unwrap();
        // Feed the engine's own master meter through the same process
        // entry the audio callback uses (engine_block finish_block),
        // loud / quiet / loud: enough 400ms windows for the getter's
        // minimum, spanning ~8 LU of level change.
        let engine = core.engine_opt().unwrap();
        let meter_state = crate::get_unified_engine(engine).meter_state() as *mut std::ffi::c_void;
        assert!(!meter_state.is_null());
        for amplitude in [0.5f32, 0.2, 0.5] {
            let samples: Vec<f32> = (0..96_000)
                .map(|i| {
                    amplitude
                        * ((2.0 * std::f32::consts::PI * 1_000.0 * i as f32) / 48_000.0).sin()
                })
                .collect();
            for chunk in samples.chunks(512) {
                unsafe {
                    crate::master_meter::hirari_master_meter_process(
                        meter_state,
                        chunk.as_ptr(),
                        chunk.as_ptr(),
                        chunk.len(),
                    );
                }
            }
        }
        let response: serde_json::Value =
            serde_json::from_str(&core.master_loudness_range_json()).unwrap();
        assert_eq!(response["ok"], true, "response: {response}");
        assert_eq!(response["source"], "master_meter_live_lra_ring", "response: {response}");
        let range = response["loudness_range_lu"]
            .as_f64()
            .unwrap_or_else(|| panic!("expected a numeric range: {response}"));
        assert!((4.0..12.0).contains(&range), "response: {response}");
        // Cumulative true peak: analysis stats[3] over the fed
        // programme. The loudest SAMPLES are the 0.5-amplitude sine
        // peaks (20*log10(0.5) ~= -6.0206), but stats[3] is the
        // FIR-oversampled true peak, which reads higher (-5.9014:
        // ~+0.12 dB of FIR ripple at 1 kHz).
        let peak = response["cumulative_true_peak_dbtp"]
            .as_f64()
            .unwrap_or_else(|| panic!("expected a numeric cumulative peak: {response}"));
        assert!(
            peak > -6.0 && (peak - (-5.901_4)).abs() < 0.02,
            "response: {response}"
        );
        // The cumulative peak never decays: feeding silence (which
        // decays the polled per-block true peaks ×0.999/block)
        // leaves it unchanged, unlike the preset's old polled peak.
        let silence: Vec<f32> = vec![0.0; 96_000];
        for chunk in silence.chunks(512) {
            unsafe {
                crate::master_meter::hirari_master_meter_process(
                    meter_state,
                    chunk.as_ptr(),
                    chunk.as_ptr(),
                    chunk.len(),
                );
            }
        }
        let after_silence: serde_json::Value =
            serde_json::from_str(&core.master_loudness_range_json()).unwrap();
        let peak_after = after_silence["cumulative_true_peak_dbtp"]
            .as_f64()
            .unwrap_or_else(|| panic!("expected a numeric cumulative peak: {after_silence}"));
        assert!(
            (peak_after - peak).abs() < 1e-6,
            "cumulative peak must not decay on silence: {peak} -> {peak_after}"
        );
    }

    #[test]
    fn master_loudness_range_generation_advances_once_per_reset_and_prepare() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().unwrap();
        let engine = core.engine_opt().unwrap();
        let meter_state =
            crate::get_unified_engine(engine).meter_state() as *mut std::ffi::c_void;
        assert!(!meter_state.is_null());

        let published_generation = |core: &HirariCore| -> u64 {
            let response: serde_json::Value =
                serde_json::from_str(&core.master_loudness_range_json()).unwrap();
            assert_eq!(response["ok"], true, "response: {response}");
            response["generation"]
                .as_u64()
                .unwrap_or_else(|| panic!("expected a numeric generation: {response}"))
        };

        // The JSON publishes the core accessor's value verbatim, so
        // the diagnostic and the epoch stamp cannot disagree.
        let initial = published_generation(&core);
        assert_eq!(
            Some(initial),
            unsafe { crate::master_meter::hirari_master_meter_generation_value(meter_state) },
            "published generation must match the meter accessor"
        );

        // Processing audio never bumps the generation: readings keep
        // accumulating in the same epoch.
        let silence = vec![0.0f32; 512];
        unsafe {
            crate::master_meter::hirari_master_meter_process(
                meter_state,
                silence.as_ptr(),
                silence.as_ptr(),
                silence.len(),
            );
        }
        assert_eq!(published_generation(&core), initial, "processing must not bump");

        // Every reset starts a new cumulative-readings epoch.
        unsafe { crate::master_meter::hirari_master_meter_reset(meter_state) };
        assert_eq!(published_generation(&core), initial + 1, "one reset, one bump");

        // Prepare routes through reset, so it bumps exactly once
        // per prepare — never twice.
        unsafe { crate::master_meter::hirari_master_meter_prepare(meter_state, 48_000.0) };
        assert_eq!(
            published_generation(&core),
            initial + 2,
            "one prepare, exactly one bump"
        );
        assert_eq!(
            Some(initial + 2),
            unsafe { crate::master_meter::hirari_master_meter_generation_value(meter_state) },
            "published generation must match the meter accessor"
        );
    }
}

#[cfg(test)]
mod manual_mtc_drop_frame_tests {
    use super::*;

    #[test]
    fn manual_mtc_drop_frame_position_uses_effective_2997_rate() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().unwrap();
        let sample_rate = core.get_sample_rate();
        assert!(sample_rate.is_finite() && sample_rate > 0.0);
        core.set_playhead(777);
        // 00:01:00;02 drop-frame: nominal 30-based index 1802 minus
        // the 2 dropped labels at the minute boundary = 1800
        // continuous frames, played at 30000/1001 fps.
        let timecode = crate::sync_transport::Timecode {
            hours: 0,
            minutes: 1,
            seconds: 0,
            frames: 2,
            fps: 29,
        };
        assert_eq!(timecode.frame_index(), 1_800);
        assert!((timecode.effective_frame_rate() - 30_000.0 / 1_001.0).abs() < 1e-12);
        let response: serde_json::Value =
            serde_json::from_str(&core.external_sync_mtc_json(0, 1, 0, 2, 29)).unwrap();
        assert_eq!(response["ok"], true, "response: {response}");
        // Hand-computed: 1800 frames at 29.97 = ~60.06s of samples.
        // Dividing by the nominal 29 instead (the P2#4 bug) lands
        // ~3.3% late — over a thousand samples apart at any rate
        // this engine runs, so the two expectations cannot blur.
        let expected = (1_800.0 * sample_rate / (30_000.0 / 1_001.0)).round();
        let nominal_29 = (1_800.0 * sample_rate / 29.0).round();
        assert!(
            (expected - nominal_29).abs() > 1_000.0,
            "fixture rates must separate the expectations: {expected} vs {nominal_29}"
        );
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "playhead {} expected ~{expected} (29.97 DF-corrected)",
            core.get_playhead()
        );
    }
}

#[cfg(test)]
mod host_external_sync_activation_tests {
    use super::*;
    use crate::sync_transport::{SyncProtocol, SyncSource};

    fn host_snapshot() -> crate::sync_transport::ExternalSyncSnapshot {
        crate::sync_transport::host_external_sync_snapshot()
    }

    fn configure(core: &HirariCore, protocol: &str, source: &str, enabled: bool) -> serde_json::Value {
        serde_json::from_str(&core.configure_external_sync_json(protocol, source, enabled))
            .expect("sync configuration JSON")
    }

    #[test]
    fn configure_json_routes_source_protocol_and_enabled_to_host_follower() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        // JSON protocol aliases and source strings map onto the same
        // enums the host follower stores (the AUDIO card's cycler
        // strings are a subset of these).
        let cases = [
            ("midi_clock", "midi:2", SyncSource::MidiPort(2), SyncProtocol::MidiClock),
            ("midi", "network:8000", SyncSource::Network(8000), SyncProtocol::MidiClock),
            ("mtc", "midi:1", SyncSource::MidiPort(1), SyncProtocol::Mtc),
            ("ltc", "audio:1", SyncSource::AudioDevice(1), SyncProtocol::Ltc),
        ];
        for (protocol, source, expected_source, expected_protocol) in cases {
            let configured = configure(&core, protocol, source, true);
            assert_eq!(configured["ok"], true, "configure {protocol}/{source}: {configured}");
            let snapshot = host_snapshot();
            assert_eq!(snapshot.source, expected_source, "{protocol}/{source}");
            assert_eq!(snapshot.protocol, expected_protocol, "{protocol}/{source}");
            assert!(snapshot.enabled, "{protocol}/{source}");
        }
        // A rejected combination (enabled internal + MTC) must not
        // reroute the host follower: the last accepted routing stands.
        let rejected = configure(&core, "mtc", "internal", true);
        assert_eq!(rejected["ok"], false, "rejected: {rejected}");
        let snapshot = host_snapshot();
        assert_eq!(snapshot.source, SyncSource::AudioDevice(1));
        assert_eq!(snapshot.protocol, SyncProtocol::Ltc);
        assert!(snapshot.enabled);
        // Disabling resets the host follower to its disabled default.
        let disabled = configure(&core, "ltc", "audio:1", false);
        assert_eq!(disabled["ok"], true, "disabled: {disabled}");
        let snapshot = host_snapshot();
        assert!(!snapshot.enabled);
        assert!(!snapshot.running);
        assert!(!snapshot.locked);
        assert_eq!(snapshot.source, SyncSource::Internal);
        assert_eq!(snapshot.protocol, SyncProtocol::MidiClock);
    }

    #[test]
    fn locked_clock_poll_chases_playhead_without_touching_engine_tempo() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        assert_eq!(configure(&core, "midi_clock", "midi:1", true)["ok"], true);
        let sample_rate = core.get_sample_rate();
        let engine_tempo = core.get_tempo();
        assert!(sample_rate.is_finite() && sample_rate > 0.0);
        assert!(engine_tempo.is_finite() && engine_tempo > 0.0);
        core.set_playhead(777);
        // Master at ~60 BPM (41_667 us per 24th-note pulse): the
        // follower locks at 24 pulses with its own ~60 BPM estimate,
        // while the conversion must use the engine tempo and leave
        // it untouched. 48 pulses = 2 follower beats.
        // Feed timestamps ride the real monotonic epoch (the poll
        // evaluates timeouts against it), ending ~1s ago.
        let base = host_sync_monotonic_us().saturating_sub(3_500_000);
        crate::sync_transport::feed_external_sync_from_host(&[0xfa], base);
        for index in 1..=48u64 {
            crate::sync_transport::feed_external_sync_from_host(&[0xf8], base + index * 41_667);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.enabled && snapshot.running && snapshot.locked, "{snapshot:?}");
        let follower_bpm = snapshot.bpm.expect("locked clock estimates a tempo");
        assert!((follower_bpm - 60.0).abs() < 0.5, "follower bpm {follower_bpm}");
        assert!(core.apply_host_external_sync_poll());
        let expected = snapshot.beat * sample_rate * 60.0 / f64::from(engine_tempo);
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "playhead {} expected ~{expected}",
            core.get_playhead()
        );
        assert_eq!(core.get_tempo(), engine_tempo, "engine tempo must not be written");
        // Declared semantics change (round-23 S3#2): this offline
        // core has no running audio driver, so the first poll's
        // `try_set_playing` failed and `is_playing` stayed false —
        // the playhead move above was the driverless edge
        // apply-once, NOT steady-state chase. (The old code reset
        // the edge on a failed start, so this test's second poll
        // moved again through that retry path; the retry fought
        // manual scrubbing while stopped and is removed.) The
        // further-beat advance below is therefore exercised
        // through the playing branch: simulate a running transport
        // at the native block layer (the driver gate lives inside
        // `try_set_playing`; the poll reads the block flag), the
        // same simulation `lib_tests_render_verification` uses.
        assert!(!core.is_playing(), "offline driverless precondition");
        unsafe {
            crate::engine_block_host::hirari_engine_block_set_playing(
                core.engine_opt().unwrap().get_core().block(),
                1,
            );
        }
        assert!(core.is_playing());
        // A further beat of pulses advances the chased playhead again.
        for index in 49..=72u64 {
            crate::sync_transport::feed_external_sync_from_host(&[0xf8], base + index * 41_667);
        }
        let snapshot = host_snapshot();
        assert!(core.apply_host_external_sync_poll());
        let expected = snapshot.beat * sample_rate * 60.0 / f64::from(engine_tempo);
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "playhead {} expected ~{expected}",
            core.get_playhead()
        );
        assert_eq!(core.get_tempo(), engine_tempo);
        assert!(core.try_set_playing(false), "cleanup simulated playing");
        assert_eq!(configure(&core, "midi_clock", "midi:1", false)["ok"], true);
    }

    #[test]
    fn locked_mtc_poll_chases_timecode_position() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        assert_eq!(configure(&core, "mtc", "midi:1", true)["ok"], true);
        let sample_rate = core.get_sample_rate();
        assert!(sample_rate.is_finite() && sample_rate > 0.0);
        core.set_playhead(777);
        // The host follower's default lock preferences are 30 fps /
        // 16 consecutive frames: feed frame indexes 30..=45
        // (00:00:01:00 ..= 00:00:01:15) as quarter frames.
        let base = host_sync_monotonic_us().saturating_sub(800_000);
        for index in 30..=45u64 {
            let timecode = crate::sync_transport::Timecode::from_frame_index(index, 30).unwrap();
            let frame_start_us = (index - 30) * 33_333;
            for part in 0..8u8 {
                let data = timecode.mtc_quarter_frame(part).unwrap();
                crate::sync_transport::feed_external_sync_from_host(
                    &[0xf1, data],
                    base + frame_start_us + u64::from(part) * 1_000,
                );
            }
        }
        let snapshot = host_snapshot();
        assert!(snapshot.enabled && snapshot.running && snapshot.locked, "{snapshot:?}");
        assert!(core.apply_host_external_sync_poll());
        let expected = 45.0 * sample_rate / 30.0;
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "playhead {} expected ~{expected}",
            core.get_playhead()
        );
        assert_eq!(configure(&core, "mtc", "midi:1", false)["ok"], true);
    }

    #[test]
    fn disabled_acquiring_or_stopped_poll_leaves_playhead_untouched() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        core.set_playhead(1_234);
        // Disabled: host bytes are ignored and the poll applies nothing.
        assert_eq!(configure(&core, "midi_clock", "midi:1", false)["ok"], true);
        crate::sync_transport::feed_external_sync_from_host(&[0xfa], 0);
        for index in 1..=48u64 {
            crate::sync_transport::feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        assert!(!host_snapshot().enabled);
        assert!(!core.apply_host_external_sync_poll());
        assert_eq!(core.get_playhead(), 1_234);
        // Enabled but still acquiring (below the 24-pulse lock): the
        // follower tracks position without moving the engine.
        assert_eq!(configure(&core, "midi_clock", "midi:1", true)["ok"], true);
        crate::sync_transport::feed_external_sync_from_host(&[0xfa], 0);
        for index in 1..=5u64 {
            crate::sync_transport::feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.enabled && snapshot.running && !snapshot.locked, "{snapshot:?}");
        assert!(!core.apply_host_external_sync_poll());
        assert_eq!(core.get_playhead(), 1_234);
        // Master stopped: running drops, the poll stays a no-op.
        crate::sync_transport::feed_external_sync_from_host(&[0xfc], 200_000);
        let snapshot = host_snapshot();
        assert!(snapshot.enabled && !snapshot.running && !snapshot.locked, "{snapshot:?}");
        assert!(!core.apply_host_external_sync_poll());
        assert_eq!(core.get_playhead(), 1_234);
        assert_eq!(configure(&core, "midi_clock", "midi:1", false)["ok"], true);
    }

    fn feed_host_timecode_frames(tc: crate::sync_transport::Timecode, start_us: u64) {
        for part in 0..8u8 {
            let data = tc.mtc_quarter_frame(part).unwrap();
            crate::sync_transport::feed_external_sync_from_host(
                &[0xf1, data],
                start_us + u64::from(part) * 1_000,
            );
        }
    }

    #[test]
    fn legacy_configure_route_locks_drop_frame_and_chases_it() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        // The AUDIO-card route carries no project fps: host
        // auto-detect must adopt the DF wire rate (29) instead of
        // rejecting every frame against the old strict 30 default.
        let configured = configure(&core, "mtc", "midi:1", true);
        assert_eq!(configured["ok"], true, "configure: {configured}");
        assert_eq!(configured["auto_detect_frame_rate"], true);
        let sample_rate = core.get_sample_rate();
        assert!(sample_rate.is_finite() && sample_rate > 0.0);
        core.set_playhead(777);
        // 16 consecutive DF frames (the default lock count) across
        // the 00:00:59;29 -> 00:01:00;02 boundary.
        let base = host_sync_monotonic_us().saturating_sub(800_000);
        let mut last_tc = crate::sync_transport::Timecode {
            hours: 0,
            minutes: 0,
            seconds: 0,
            frames: 0,
            fps: 29,
        };
        for index in 0..16u64 {
            last_tc = crate::sync_transport::Timecode::from_frame_index(1_790 + index, 29).unwrap();
            feed_host_timecode_frames(last_tc, base + index * 33_333);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.enabled && snapshot.running && snapshot.locked, "DF via legacy route: {snapshot:?}");
        assert_eq!(snapshot.detected_fps, Some(29));
        assert_eq!(snapshot.timecode, Some(last_tc));
        assert!(core.apply_host_external_sync_poll());
        let expected = (last_tc.frame_index() as f64 * sample_rate / last_tc.effective_frame_rate()).round();
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "playhead {} expected ~{expected} (29.97 DF)",
            core.get_playhead()
        );
        assert_eq!(configure(&core, "mtc", "midi:1", false)["ok"], true);
    }

    #[test]
    fn legacy_configure_route_locks_25fps_stream() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        assert_eq!(configure(&core, "mtc", "midi:1", true)["ok"], true);
        let base = host_sync_monotonic_us().saturating_sub(800_000);
        for index in 0..16u64 {
            let tc = crate::sync_transport::Timecode::from_frame_index(200 + index, 25).unwrap();
            feed_host_timecode_frames(tc, base + index * 40_000);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.locked && snapshot.running, "25fps via legacy route: {snapshot:?}");
        assert_eq!(snapshot.detected_fps, Some(25));
        let position = crate::sync_transport::host_transport_position(48_000.0, 120.0).unwrap();
        assert_eq!(position.samples, (215.0f64 * 48_000.0 / 25.0).round() as u64);
        assert_eq!(configure(&core, "mtc", "midi:1", false)["ok"], true);
    }

    #[test]
    fn prefs_route_strict_30_honestly_idles_on_drop_frame_and_explicit_29_locks() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        let configure_prefs = |protocol: &str, prefs: &str| -> serde_json::Value {
            serde_json::from_str(
                &core.configure_external_sync_with_prefs_json(protocol, "midi:1", true, Some(prefs)),
            )
            .expect("sync preferences JSON")
        };
        // Explicit strict preferences are honored verbatim: a DF
        // stream against project_fps=30 with auto-detect off never
        // locks (declared mismatch behavior), though assembly and
        // the snapshot still track the stream.
        let configured =
            configure_prefs("mtc", r#"{"project_fps":30,"auto_detect_frame_rate":false,"lock_frames":3}"#);
        assert_eq!(configured["ok"], true, "strict configure: {configured}");
        assert_eq!(configured["project_fps"], 30);
        assert_eq!(configured["auto_detect_frame_rate"], false);
        let base = host_sync_monotonic_us().saturating_sub(800_000);
        let mut last_tc = crate::sync_transport::Timecode {
            hours: 0,
            minutes: 0,
            seconds: 0,
            frames: 0,
            fps: 29,
        };
        for index in 0..5u64 {
            last_tc = crate::sync_transport::Timecode::from_frame_index(1_798 + index, 29).unwrap();
            feed_host_timecode_frames(last_tc, base + index * 40_000);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.enabled && !snapshot.locked, "DF vs strict 30: {snapshot:?}");
        assert_eq!(snapshot.project_fps, 30);
        assert_eq!(snapshot.detected_fps, None);
        assert_eq!(snapshot.timecode, Some(last_tc));
        assert_eq!(crate::sync_transport::host_transport_position(48_000.0, 120.0), None);
        // The same DF stream locks once the carried project rate
        // matches it (preferred plumbing path).
        let configured =
            configure_prefs("mtc", r#"{"project_fps":29,"auto_detect":false,"lock_frames":3}"#);
        assert_eq!(configured["ok"], true, "explicit-29 configure: {configured}");
        assert_eq!(configured["project_fps"], 29);
        for index in 0..3u64 {
            let tc = crate::sync_transport::Timecode::from_frame_index(1_798 + index, 29).unwrap();
            feed_host_timecode_frames(tc, base + 500_000 + index * 40_000);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.locked && snapshot.running, "DF vs explicit 29: {snapshot:?}");
        assert_eq!(snapshot.project_fps, 29);
        assert_eq!(snapshot.detected_fps, Some(29));
        // A full SyncProjectSettings document routes through its
        // nested timecode prefs.
        let settings = crate::sync_transport::SyncProjectSettings {
            source: SyncSource::MidiPort(1),
            protocol: SyncProtocol::Mtc,
            enabled: true,
            timecode: crate::sync_transport::TimecodeLockPreferences {
                lock_frames: 2,
                drop_out_frames: 10,
                inhibit_restart_ms: 500,
                auto_detect_frame_rate: false,
                project_fps: 25,
            },
            midi_clock: crate::sync_transport::MidiClockPreferences {
                follows_project_position: false,
                always_send_start: false,
                send_clock_in_stop: false,
            },
            midi_destinations: vec![],
            mmc_device_id: 0x7f,
        };
        let settings_json = settings.to_json().unwrap();
        let configured: serde_json::Value = serde_json::from_str(
            &core.configure_external_sync_with_prefs_json("mtc", "midi:1", true, Some(&settings_json)),
        )
        .unwrap();
        assert_eq!(configured["ok"], true, "settings-doc configure: {configured}");
        assert_eq!(configured["project_fps"], 25);
        for index in 0..2u64 {
            let tc = crate::sync_transport::Timecode::from_frame_index(50 + index, 25).unwrap();
            feed_host_timecode_frames(tc, base + 900_000 + index * 40_000);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.locked, "25fps vs settings-doc 25: {snapshot:?}");
        assert_eq!(snapshot.project_fps, 25);
        assert_eq!(configure(&core, "mtc", "midi:1", false)["ok"], true);
    }

    #[test]
    fn prefs_route_rejects_invalid_preferences_without_touching_host_follower() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        assert_eq!(configure(&core, "mtc", "midi:1", true)["ok"], true);
        let before = host_snapshot();
        for prefs in [
            r#"{"project_fps":26}"#,
            r#"{"project_fps":"29"}"#,
            r#"{"lock_frames":0}"#,
            r#"{"auto_detect_frame_rate":"yes"}"#,
            "{not json",
            r#"{"timecode":{"project_fps":99}}"#,
        ] {
            let rejected: serde_json::Value = serde_json::from_str(
                &core.configure_external_sync_with_prefs_json("mtc", "midi:2", true, Some(prefs)),
            )
            .unwrap();
            assert_eq!(rejected["ok"], false, "prefs {prefs}: {rejected}");
            assert_eq!(rejected["code"], "invalid_sync_preferences", "prefs {prefs}");
            assert_eq!(host_snapshot(), before, "host follower untouched by {prefs}");
        }
        // Absent/empty preferences are the legacy host auto-detect route.
        let configured: serde_json::Value = serde_json::from_str(
            &core.configure_external_sync_with_prefs_json("mtc", "midi:1", true, None),
        )
        .unwrap();
        assert_eq!(configured["ok"], true, "None prefs: {configured}");
        assert_eq!(configured["auto_detect_frame_rate"], true);
        assert_eq!(configure(&core, "mtc", "midi:1", false)["ok"], true);
    }

    #[test]
    fn stored_settings_route_threads_project_fps_and_mmc_to_host_follower() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        // The persisted production shape: a full
        // `SyncProjectSettings` document with a real project rate
        // (29 = 29.97 DF, strict) and a device-specific MMC id.
        let stored = crate::sync_transport::SyncProjectSettings {
            source: SyncSource::MidiPort(1),
            protocol: SyncProtocol::Mtc,
            enabled: true,
            timecode: crate::sync_transport::TimecodeLockPreferences {
                lock_frames: 3,
                drop_out_frames: 10,
                inhibit_restart_ms: 500,
                auto_detect_frame_rate: false,
                project_fps: 29,
            },
            midi_clock: crate::sync_transport::MidiClockPreferences {
                follows_project_position: false,
                always_send_start: false,
                send_clock_in_stop: false,
            },
            midi_destinations: vec![],
            mmc_device_id: 7,
        };
        let configured: serde_json::Value = serde_json::from_str(
            &core.configure_external_sync_from_settings_json(&stored.to_json().unwrap()),
        )
        .unwrap();
        assert_eq!(configured["ok"], true, "stored settings: {configured}");
        assert_eq!(configured["project_fps"], 29);
        assert_eq!(configured["auto_detect_frame_rate"], false);
        assert_eq!(configured["mmc_device_id"], 7);
        let snapshot = host_snapshot();
        assert_eq!(snapshot.project_fps, 29, "stored fps reaches follower: {snapshot:?}");
        assert_eq!(snapshot.mmc_device_id, 7, "stored MMC id reaches follower");
        // The stored strict-29 prefs lock the DF wire stream (the
        // load -> configure production path replacing auto-detect).
        let base = host_sync_monotonic_us().saturating_sub(800_000);
        for index in 0..3u64 {
            let tc = crate::sync_transport::Timecode::from_frame_index(1_798 + index, 29).unwrap();
            feed_host_timecode_frames(tc, base + index * 40_000);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.locked && snapshot.running, "DF vs stored 29: {snapshot:?}");
        assert_eq!(snapshot.detected_fps, Some(29));
        // Invalid stored documents reject before either side moves.
        let before = host_snapshot();
        let mut poisoned: serde_json::Value =
            serde_json::from_str(&stored.to_json().unwrap()).unwrap();
        poisoned["mmc_device_id"] = serde_json::json!(0x80);
        for document in [
            "{not json".to_owned(),
            poisoned.to_string(),
        ] {
            let rejected: serde_json::Value = serde_json::from_str(
                &core.configure_external_sync_from_settings_json(&document),
            )
            .unwrap();
            assert_eq!(rejected["ok"], false, "document {document}: {rejected}");
            assert_eq!(rejected["code"], "invalid_sync_preferences");
            assert_eq!(host_snapshot(), before, "host follower untouched");
        }
        // A flat prefs fragment carrying `mmc_device_id` threads it too.
        let configured: serde_json::Value = serde_json::from_str(
            &core.configure_external_sync_with_prefs_json(
                "mtc",
                "midi:1",
                true,
                Some(r#"{"project_fps":29,"auto_detect":false,"lock_frames":3,"mmc_device_id":9}"#),
            ),
        )
        .unwrap();
        assert_eq!(configured["ok"], true, "flat fragment: {configured}");
        assert_eq!(host_snapshot().mmc_device_id, 9);
        assert_eq!(configure(&core, "mtc", "midi:1", false)["ok"], true);
    }

    // --- Round-23 S3 edge-state residuals ---

    fn poll_decision(
        timed_out: bool,
        preview: bool,
        chaseable: bool,
        engine_and_position_available: bool,
        playing: bool,
        was_chaseable: bool,
    ) -> (HostSyncPollAction, Option<bool>) {
        host_sync_poll_decision(
            HostSyncPollInputs {
                timed_out,
                preview,
                chaseable,
                engine_and_position_available,
                playing,
            },
            was_chaseable,
        )
    }

    /// S3#1 (decision level): a chaseable poll whose engine or
    /// position is unavailable must not consume the edge. The
    /// production `engine_opt` is always present on a live core, so
    /// the absent-engine half of the availability gate is exercised
    /// here at the decision seam both halves feed; the next poll
    /// with engine+position available fires the same edge.
    #[test]
    fn unavailable_poll_preserves_chase_edge_for_next_poll() {
        let (action, new_was) = poll_decision(false, false, true, false, false, false);
        assert_eq!(action, HostSyncPollAction::NoOp);
        assert_eq!(new_was, None, "edge preserved: was stays false for the next poll");
        // Next poll, engine+position now available: the preserved
        // edge auto-starts exactly once.
        let (action, new_was) = poll_decision(false, false, true, true, false, false);
        assert_eq!(action, HostSyncPollAction::ChaseStartOnce);
        assert_eq!(new_was, Some(true));
        // Unavailability after the edge was consumed also preserves it.
        let (action, new_was) = poll_decision(false, false, true, false, false, true);
        assert_eq!(action, HostSyncPollAction::NoOp);
        assert_eq!(new_was, None, "consumed edge preserved under unavailability");
    }

    /// S3#2 (decision level): a failed driverless start applies its
    /// position once on the edge poll, then suppresses while still
    /// stopped; playing later resumes steady-state chase.
    #[test]
    fn failed_driverless_start_applies_once_then_suppresses_while_stopped() {
        let (action, new_was) = poll_decision(false, false, true, true, false, false);
        assert_eq!(action, HostSyncPollAction::ChaseStartOnce);
        assert_eq!(new_was, Some(true), "failed start must not reset the edge");
        for _ in 0..2 {
            assert_eq!(
                poll_decision(false, false, true, true, false, true),
                (HostSyncPollAction::SuppressBeyondEdge, Some(true))
            );
        }
        assert_eq!(
            poll_decision(false, false, true, true, true, true),
            (HostSyncPollAction::ApplyPosition, Some(true))
        );
    }

    /// S3#3 (decision level): preview polls track the snapshot
    /// chaseable value without applying, and a timeout during
    /// preview neither clears the edge nor requests a stop.
    #[test]
    fn preview_and_timeout_decisions_keep_edge_consistent() {
        // Timeout during preview: edge preserved, engine not stopped.
        assert_eq!(
            poll_decision(true, true, false, false, false, true),
            (HostSyncPollAction::NoOp, None)
        );
        // Timeout outside preview: edge cleared, chase stopped.
        assert_eq!(
            poll_decision(true, false, false, false, false, true),
            (HostSyncPollAction::StopOnTimeout, Some(false))
        );
        // Lock acquired during preview is consumed as observed.
        assert_eq!(
            poll_decision(false, true, true, false, false, false),
            (HostSyncPollAction::NoOp, Some(true))
        );
        // Lock lost during preview resets the edge.
        assert_eq!(
            poll_decision(false, true, false, false, false, true),
            (HostSyncPollAction::NoOp, Some(false))
        );
    }

    fn feed_locked_midi_clock(ending_us_ago: u64) {
        // 48 pulses (2 beats at ~60 BPM) ending `ending_us_ago`
        // before now, so polls run before the ~2s follower timeout.
        let base = host_sync_monotonic_us().saturating_sub(ending_us_ago + 48 * 41_667);
        crate::sync_transport::feed_external_sync_from_host(&[0xfa], base);
        for index in 1..=48u64 {
            crate::sync_transport::feed_external_sync_from_host(&[0xf8], base + index * 41_667);
        }
        let snapshot = host_snapshot();
        assert!(
            snapshot.enabled && snapshot.running && snapshot.locked,
            "{snapshot:?}"
        );
    }

    /// S3#2 (integration): on a driverless offline core the chase
    /// edge applies once; repeated polls while stopped must not
    /// fight a manual scrub (the playhead sentinel survives).
    #[test]
    fn driverless_chase_edge_applies_once_and_does_not_fight_manual_scrub() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        assert_eq!(configure(&core, "midi_clock", "midi:1", true)["ok"], true);
        let sample_rate = core.get_sample_rate();
        let engine_tempo = core.get_tempo();
        feed_locked_midi_clock(1_500_000);
        core.set_playhead(777);
        assert!(core.apply_host_external_sync_poll(), "edge poll applies once");
        // Driverless precondition: the edge start could not take.
        assert!(!core.is_playing(), "offline core must stay stopped (no driver)");
        let snapshot = host_snapshot();
        let expected = snapshot.beat * sample_rate * 60.0 / f64::from(engine_tempo);
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "playhead {} expected ~{expected}",
            core.get_playhead()
        );
        // Manual scrub while stopped: later polls must leave it alone.
        core.set_playhead(424_242);
        assert!(!core.apply_host_external_sync_poll());
        assert_eq!(core.get_playhead(), 424_242);
        assert!(!core.apply_host_external_sync_poll());
        assert_eq!(core.get_playhead(), 424_242);
        assert_eq!(configure(&core, "midi_clock", "midi:1", false)["ok"], true);
    }

    /// S3#3 (integration): a lock acquired, observed, and locally
    /// stopped during recording preview must not be seen as a fresh
    /// edge (and auto-restarted) after preview ends.
    #[test]
    fn local_stop_during_recording_preview_is_not_auto_restarted_after_preview() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        assert_eq!(configure(&core, "midi_clock", "midi:1", true)["ok"], true);
        let sample_rate = core.get_sample_rate();
        core.start_recording_capture(sample_rate as f32, 2, 128, 0)
            .unwrap();
        assert!(core.recording_preview_active());
        // Lock lands while preview suppresses application.
        feed_locked_midi_clock(800_000);
        // Local stop pressed during preview.
        assert!(core.try_set_playing(false));
        assert!(!core.apply_host_external_sync_poll(), "preview poll applies nothing");
        let _ = core.stop_recording_preview();
        assert!(!core.recording_preview_active());
        // Preview pins the playhead at the capture start, so the
        // sentinel (the stopped transport's resting position) is
        // placed here, after preview ends.
        core.set_playhead(555_555);
        assert_eq!(core.get_playhead(), 555_555);
        // Post-preview: no fresh edge, no restart, sentinel survives.
        assert!(
            !core.apply_host_external_sync_poll(),
            "preview-window lock must not auto-restart after preview"
        );
        assert_eq!(core.get_playhead(), 555_555);
        assert!(!core.is_playing());
        assert_eq!(configure(&core, "midi_clock", "midi:1", false)["ok"], true);
    }
}
