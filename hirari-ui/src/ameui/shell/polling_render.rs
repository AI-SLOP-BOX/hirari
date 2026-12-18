//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;

/// One in-flight export-queue run (round-10 R1): the folder picked for
/// RUN QUEUE, how many jobs it started with, and how many have been
/// confirmed. The app struct lives in `ameui/mod.rs` (outside this
/// change's ownership) and has no field for queue-run state, and the
/// app is `Rc`-bound to its creating thread by construction, so the
/// run context lives in a thread-local instead. It is cleared on every
/// terminal path (queue drained, failure, cancel) and keyed by the
/// core's address, so a stale context from an abandoned app on the
/// same thread can never drive a different core.
struct ExportQueueRun {
    core_ptr: usize,
    output_dir: std::path::PathBuf,
    total: usize,
    completed: usize,
    /// Name of the job currently on the render worker (the bridge
    /// queue's front job, peeked not popped), `None` between jobs.
    current_name: Option<String>,
    current_destination: Option<std::path::PathBuf>,
}

thread_local! {
    static EXPORT_QUEUE_RUN: std::cell::RefCell<Option<ExportQueueRun>> =
        std::cell::RefCell::new(None);
}

fn export_queue_run_with<R>(f: impl FnOnce(&mut Option<ExportQueueRun>) -> R) -> R {
    EXPORT_QUEUE_RUN.with(|slot| f(&mut slot.borrow_mut()))
}

/// One encoder-format stems batch in its settle-encode phase: the
/// batch itself rendered PCM16 WAV stems (format 0, which core names
/// `.wav` regardless and validates as WAV), and each published WAV is
/// encoded to the chosen codec one per poll tick once the batch
/// completes. Armed at `stem_batch_prepare` time with the codec +
/// lossy bitrate; seeded with the batch's WAV outputs at Complete.
/// Same thread-local/keyed-by-core rationale as `ExportQueueRun`; no
/// app-struct field (see `ameui/mod.rs`, untouched by this change).
struct StemEncodeRun {
    core_ptr: usize,
    codec: &'static str,
    extension: &'static str,
    bitrate_kbps: u32,
    /// WAV stems still to encode, front first.
    pending: std::collections::VecDeque<std::path::PathBuf>,
    total: usize,
    encoded: usize,
}

thread_local! {
    static STEM_ENCODE_RUN: std::cell::RefCell<Option<StemEncodeRun>> =
        std::cell::RefCell::new(None);
}

fn stem_encode_run_with<R>(f: impl FnOnce(&mut Option<StemEncodeRun>) -> R) -> R {
    STEM_ENCODE_RUN.with(|slot| f(&mut slot.borrow_mut()))
}

fn arm_stem_encode_run(
    core_ptr: usize,
    codec: &'static str,
    extension: &'static str,
    bitrate_kbps: u32,
) {
    stem_encode_run_with(|slot| {
        *slot = Some(StemEncodeRun {
            core_ptr,
            codec,
            extension,
            bitrate_kbps,
            pending: std::collections::VecDeque::new(),
            total: 0,
            encoded: 0,
        });
    });
}

/// Clears the encode run for `core_ptr` only, so a stale context from
/// an abandoned app on the same thread can never drive a different
/// core (and clearing for one core never drops another's run).
fn clear_stem_encode_run(core_ptr: usize) {
    stem_encode_run_with(|slot| {
        if slot.as_ref().is_some_and(|run| run.core_ptr == core_ptr) {
            *slot = None;
        }
    });
}

fn stem_encode_pending_for(core_ptr: usize) -> bool {
    stem_encode_run_with(|slot| {
        slot.as_ref()
            .is_some_and(|run| run.core_ptr == core_ptr && !run.pending.is_empty())
    })
}

/// Seeds an armed encode run with the completed batch's WAV outputs.
/// Returns false when no run is armed for this core (WAV-family
/// batch) or the batch published nothing.
fn seed_stem_encode_run(core_ptr: usize, outputs: Vec<std::path::PathBuf>) -> bool {
    if outputs.is_empty() {
        return false;
    }
    stem_encode_run_with(|slot| {
        let Some(run) = slot.as_mut() else {
            return false;
        };
        if run.core_ptr != core_ptr {
            return false;
        }
        run.total = outputs.len();
        run.encoded = 0;
        run.pending = outputs.into_iter().collect();
        true
    })
}

/// Display name for one stem WAV in encode captions (the track's
/// file stem; the `.wav` extension is the batch's, not the stem's).
fn stem_encode_name(wav: &std::path::Path) -> String {
    wav.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| wav.display().to_string())
}

/// Codec destination for one stem WAV: extension swapped to the
/// codec's, suffixing `_2`, `_3`, … (queue naming) while the path is
/// taken — the encode wrapper writes the destination directly, so
/// the collision choice happens here, before calling it. `exists`
/// is the pure-helper seam for tests.
fn stem_encode_destination_with(
    wav: &std::path::Path,
    extension: &str,
    mut exists: impl FnMut(&std::path::Path) -> bool,
) -> std::path::PathBuf {
    let stem = stem_encode_name(wav);
    let parent = wav.parent().unwrap_or_else(|| std::path::Path::new(""));
    let mut candidate = parent.join(format!("{stem}.{extension}"));
    let mut suffix = 2usize;
    while exists(&candidate) {
        candidate = parent.join(format!("{stem}_{suffix}.{extension}"));
        suffix += 1;
    }
    candidate
}

fn stem_encode_destination(wav: &std::path::Path, extension: &str) -> std::path::PathBuf {
    stem_encode_destination_with(wav, extension, |path| {
        std::fs::symlink_metadata(path).is_ok()
    })
}

fn stem_encode_progress_caption(index: usize, total: usize, wav: &std::path::Path) -> String {
    format!("Encoding stem {index}/{total} · {}", stem_encode_name(wav))
}

fn stem_encode_failure_caption(wav: &std::path::Path, detail: &str) -> String {
    format!("Stem encode failed for {}: {detail}", stem_encode_name(wav))
}

/// Pure ffmpeg-gate decision over one `export_ffmpeg_gate_json`
/// document: `None` when the gate passes, else the failure detail
/// (error, else code, else the ffmpeg-required fallback). Malformed
/// documents fail as the fallback rather than passing silently.
fn ffmpeg_gate_failure_detail(document: &str) -> Option<String> {
    let gate: serde_json::Value = serde_json::from_str(document).unwrap_or_default();
    if gate["ok"].as_bool().unwrap_or(false) {
        return None;
    }
    Some(
        gate["error"]
            .as_str()
            .or_else(|| gate["code"].as_str())
            .unwrap_or("ffmpeg is required for this export format")
            .to_owned(),
    )
}

fn ffmpeg_gate_failure(core: &HirariCore, codec: &str) -> Option<String> {
    ffmpeg_gate_failure_detail(&core.export_ffmpeg_gate_json(codec))
}

/// Human detail for a refused post-render loudness normalization. The
/// silent-programme refusal is the case the user can act on (render
/// audio first); decode/IO refusals surface the core message as-is.
fn loudness_normalize_refusal(error: &hirari_core_bridge::export::WavExportError) -> String {
    use hirari_core_bridge::export::WavExportError;
    match error {
        WavExportError::SilentBuffer => "silent programme — no loudness to normalize".to_owned(),
        WavExportError::Io(message) => message.clone(),
        other => format!("{other:?}"),
    }
}

/// Applies the stored export loudness preset (the EXPORT card picker,
/// also the queue button's preset) to one already-published WAV file:
/// measure → ceiling-capped gain → atomic rewrite at the decoded bit
/// depth. Returns the achieved normalization outcome (applied gain,
/// achieved loudness when measurable, ceiling-capped and
/// unmeasured-fallback flags). The gain lands on the
/// exported file only; project/master state is never touched.
fn normalize_published_wav_loudness(
    path: &std::path::Path,
    target_lufs: f32,
    ceiling_dbtp: f32,
) -> Result<
    hirari_core_bridge::export::LoudnessNormalizeOutcome,
    hirari_core_bridge::export::WavExportError,
> {
    hirari_core_bridge::export::normalize_wav_file_loudness(path, target_lufs, ceiling_dbtp)
}

/// [`normalize_published_wav_loudness`] for the single-WAV settle
/// only: the achieved loudness is remeasured on the gained samples
/// (one extra analyzer pass) instead of estimated as
/// `integrated + applied`, so the caption's achieved number is a
/// measurement even when the gain moved quiet blocks across the
/// −70 LUFS gate. Queue/encoder settles keep the estimate wrapper
/// above (no caption claims their loudness, so they pay nothing).
fn normalize_published_wav_loudness_measured(
    path: &std::path::Path,
    target_lufs: f32,
    ceiling_dbtp: f32,
) -> Result<
    hirari_core_bridge::export::LoudnessNormalizeOutcome,
    hirari_core_bridge::export::WavExportError,
> {
    hirari_core_bridge::export::normalize_wav_file_loudness_measured(
        path,
        target_lufs,
        ceiling_dbtp,
    )
}

/// Runs the measured single-WAV settle on a worker thread
/// (batch 439): decode + measure + remeasure + rewrite used to
/// freeze the poll thread for the whole file. The error crosses
/// as `(silent_refusal, refusal_detail)` so the poll side keeps
/// the exact caption/removal semantics without the error type.
fn spawn_single_wav_loudness_settle(
    path: std::path::PathBuf,
    target_lufs: f32,
    ceiling_dbtp: f32,
) -> std::sync::mpsc::Receiver<
    Result<hirari_core_bridge::export::LoudnessNormalizeOutcome, (bool, String)>,
> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = normalize_published_wav_loudness_measured(&path, target_lufs, ceiling_dbtp)
            .map_err(|error| {
                let silent = matches!(
                    error,
                    hirari_core_bridge::export::WavExportError::SilentBuffer
                );
                (silent, loudness_normalize_refusal(&error))
            });
        let _ = sender.send(result);
    });
    receiver
}

/// Estimate-form variant of [`spawn_single_wav_loudness_settle`]
/// for queue WAV jobs (batch 440): same thread-crossing shape,
/// but the normalize is `normalize_wav_file_loudness` (the
/// queue's estimate form) instead of the measured one.
fn spawn_queue_wav_loudness_settle(
    path: std::path::PathBuf,
    target_lufs: f32,
    ceiling_dbtp: f32,
) -> std::sync::mpsc::Receiver<
    Result<hirari_core_bridge::export::LoudnessNormalizeOutcome, (bool, String)>,
> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result =
            normalize_published_wav_loudness(&path, target_lufs, ceiling_dbtp).map_err(|error| {
                let silent = matches!(
                    error,
                    hirari_core_bridge::export::WavExportError::SilentBuffer
                );
                (silent, loudness_normalize_refusal(&error))
            });
        let _ = sender.send(result);
    });
    receiver
}

/// One in-flight queue WAV loudness settle (batch 440). Lives in a
/// thread-local beside `EXPORT_QUEUE_RUN` (same keyed-by-core
/// rationale): the settle thread's receiver is harvested by the
/// poll before the queue advances; a name mismatch with the run
/// context discards the result.
struct QueueLoudnessSettleRun {
    core_ptr: usize,
    name: String,
    receiver: std::sync::mpsc::Receiver<
        Result<hirari_core_bridge::export::LoudnessNormalizeOutcome, (bool, String)>,
    >,
}

thread_local! {
    static QUEUE_LOUDNESS_SETTLE: std::cell::RefCell<Option<QueueLoudnessSettleRun>> =
        std::cell::RefCell::new(None);
}

fn queue_loudness_settle_with<R>(f: impl FnOnce(&mut Option<QueueLoudnessSettleRun>) -> R) -> R {
    QUEUE_LOUDNESS_SETTLE.with(|slot| f(&mut slot.borrow_mut()))
}

/// Caption (and silent-refusal file removal) for a finished
/// single-WAV settle thread result — the exact strings the
/// synchronous settle produced before batch 439.
fn single_wav_settle_caption(
    result: &Result<hirari_core_bridge::export::LoudnessNormalizeOutcome, (bool, String)>,
    destination: &std::path::Path,
    target_lufs: f32,
) -> String {
    match result {
        Ok(outcome) => loudness_normalized_caption(outcome, target_lufs),
        Err((true, _)) => {
            let _ = std::fs::remove_file(destination);
            "Export failed: loudness normalize refused — silent programme has no loudness to normalize"
                .to_owned()
        }
        Err((false, detail)) => {
            format!("Audio exported (loudness normalize skipped: {detail})")
        }
    }
}

/// Caption for a single-WAV bounce whose loudness normalization
/// succeeded, built from the achieved outcome so it claims only what
/// the gain actually did (round-30 P2-1). The single-WAV settle feeds
/// it the remeasured outcome (see
/// `normalize_published_wav_loudness_measured`), so the achieved
/// loudness named here is measured on the gained samples:
/// * reached the target → "normalized to {target} LUFS ({db:+.1} dB)"
///   (byte-identical to the caption before this outcome existed);
/// * ceiling-capped → "normalized toward {target} LUFS —
///   ceiling-capped at {achieved:.1} LUFS ({db:+.1} dB)", naming the
///   loudness the capped gain landed on;
/// * unmeasured fallback (short / multichannel / out-of-range
///   programme the gated analyzer cannot measure) →
///   "peak-normalized to {ceiling} dBTP (loudness unmeasured)" —
///   a peak result carrying no LUFS claim at all.
/// The loudness half of a normalized-export caption (the variant
/// wording `loudness_normalized_caption` prefixes with
/// "Audio exported ·"), shared with queue job completion captions so
/// a queue job claims exactly what the corresponding single export
/// would claim for the same outcome.
fn loudness_outcome_suffix(
    outcome: &hirari_core_bridge::export::LoudnessNormalizeOutcome,
    target_lufs: f32,
) -> String {
    if outcome.peak_normalized_fallback {
        format!(
            "peak-normalized to {} dBTP (loudness unmeasured)",
            outcome.ceiling_dbtp
        )
    } else if outcome.ceiling_capped {
        match outcome.achieved_lufs {
            Some(achieved_lufs) => format!(
                "normalized toward {target_lufs:.0} LUFS — ceiling-capped at {achieved_lufs:.1} LUFS ({applied_db:+.1} dB)",
                applied_db = outcome.applied_db
            ),
            // Unreachable by construction (capped outcomes are
            // measured), but an unmeasured outcome must never be
            // captioned with a LUFS claim.
            None => format!(
                "peak-normalized to {} dBTP (loudness unmeasured)",
                outcome.ceiling_dbtp
            ),
        }
    } else {
        format!(
            "normalized to {target_lufs:.0} LUFS ({applied_db:+.1} dB)",
            applied_db = outcome.applied_db
        )
    }
}

fn loudness_normalized_caption(
    outcome: &hirari_core_bridge::export::LoudnessNormalizeOutcome,
    target_lufs: f32,
) -> String {
    format!(
        "Audio exported · {}",
        loudness_outcome_suffix(outcome, target_lufs)
    )
}

/// Skipped-normalize suffix for the queue captions, wording-matched
/// to the single-WAV settle's non-silent error caption
/// ("Audio exported (loudness normalize skipped: {detail})"): the
/// published file was kept and exported unnormalized, so the queue
/// suffix names exactly that skip and the core refusal detail.
fn loudness_normalize_skipped_suffix(error: &hirari_core_bridge::export::WavExportError) -> String {
    format!(
        "loudness normalize skipped: {}",
        loudness_normalize_refusal(error)
    )
}

/// What a WAV queue job's post-publish normalize decided (round-35
/// P2-3). Error-class map, mirroring the single-WAV settle exactly:
/// * `SilentBuffer` — the true refusal (no programme to normalize):
///   the unnormalized file is removed and the job settles `failed`;
/// * every other `WavExportError` — decode-capacity (`Io` carrying
///   the decoder's 512 MiB / 134,217,728-sample limit message),
///   plain IO, unsupported format, invalid rate/channels, empty or
///   non-finite decoded samples: the successfully bounced file is
///   KEPT, the job settles `completed`, and the completion caption
///   carries the skipped-loudness suffix instead of a loudness claim.
/// Deleting the bounce for those classes was data loss: a long
/// programme (>~23 min stereo/48k) bounces and publishes fine, then
/// the normalize decode refuses it past the core sample cap.
#[derive(Debug, PartialEq)]
enum QueueWavLoudnessSettle {
    Normalized(hirari_core_bridge::export::LoudnessNormalizeOutcome),
    Refused { message: String },
    Skipped { suffix: String },
}

impl QueueWavLoudnessSettle {
    fn removes_published_file(&self) -> bool {
        matches!(self, Self::Refused { .. })
    }

    fn fails_job(&self) -> bool {
        matches!(self, Self::Refused { .. })
    }
}

/// Pure queue-WAV settle decision over one normalize result.
fn queue_wav_loudness_settle(
    name: &str,
    result: Result<
        hirari_core_bridge::export::LoudnessNormalizeOutcome,
        hirari_core_bridge::export::WavExportError,
    >,
) -> QueueWavLoudnessSettle {
    use hirari_core_bridge::export::WavExportError;
    match result {
        Ok(outcome) => QueueWavLoudnessSettle::Normalized(outcome),
        Err(WavExportError::SilentBuffer) => QueueWavLoudnessSettle::Refused {
            message: format!(
                "loudness normalize refused for {name}: {}",
                loudness_normalize_refusal(&WavExportError::SilentBuffer)
            ),
        },
        Err(error) => QueueWavLoudnessSettle::Skipped {
            suffix: loudness_normalize_skipped_suffix(&error),
        },
    }
}

/// Completion caption for one settled queue job. `suffix` is the
/// job's loudness outcome wording when the job normalized — or the
/// skipped-normalize wording when its published file was kept
/// unnormalized (and the bridge confirmed completion); `None`
/// (normalize off, unreadable job, or a refused/failed settle)
/// leaves the caption byte-identical to the pre-outcome wording.
fn queue_job_completed_caption(
    index: usize,
    total: usize,
    name: &str,
    suffix: Option<&str>,
) -> String {
    let base = format!("Exported queue job {index}/{total}: {name}");
    match suffix {
        Some(suffix) => format!("{base} · {suffix}"),
        None => base,
    }
}

/// Whole-queue completion caption. Same suffix rule as
/// `queue_job_completed_caption`: appended only for a normalized
/// final job the bridge confirmed.
fn queue_finished_caption(
    completed: usize,
    output_dir: &std::path::Path,
    suffix: Option<&str>,
) -> String {
    let base = format!(
        "Export queue finished: {completed} file(s) in {}",
        output_dir.display()
    );
    match suffix {
        Some(suffix) => format!("{base} · {suffix}"),
        None => base,
    }
}

/// The in-flight queue job's `(name, destination)` for `core_ptr`, if
/// a queue run is on the worker right now (same thread-local the
/// settle path reads).
fn export_queue_current_run(core_ptr: usize) -> Option<(String, Option<std::path::PathBuf>)> {
    export_queue_run_with(|slot| {
        let run = slot.as_ref()?;
        if run.core_ptr != core_ptr {
            return None;
        }
        Some((run.current_name.clone()?, run.current_destination.clone()))
    })
}

/// Loudness-normalization request of the front queue job named
/// `name`, read from the queue snapshot.
struct ExportQueueJobLoudness {
    target_lufs: f32,
    codec: String,
    bit_depth: u32,
}

/// The loudness request of the queue job named `name` when it asked
/// for normalization; `None` (not normalized, unreadable snapshot)
/// leaves the settle exactly as it was. WAV jobs normalize on their
/// published file in the poll; non-WAV jobs normalize inside their
/// settle encode (core) and the bridge returns the outcome on the
/// settle response (batch 427).
fn export_queue_job_loudness(core: &HirariCore, name: &str) -> Option<ExportQueueJobLoudness> {
    let snapshot: serde_json::Value =
        serde_json::from_str(&core.export_queue_snapshot_json()).unwrap_or_default();
    let jobs = snapshot["jobs"].as_array()?;
    let job = jobs.iter().find(|job| job["name"].as_str() == Some(name))?;
    if job["normalize"].as_bool() != Some(true) {
        return None;
    }
    let target = job["lufs_target"].as_f64()? as f32;
    if !target.is_finite() {
        return None;
    }
    Some(ExportQueueJobLoudness {
        target_lufs: target,
        codec: job["codec"].as_str()?.to_owned(),
        bit_depth: job["bit_depth"].as_u64()? as u32,
    })
}

/// Scratch WAV for one single (non-queue) FLAC/AIFF/MP3/AAC export:
/// unique hidden file beside the chosen destination, mirroring the
/// bridge queue's scratch naming. The bounce renders PCM16 here;
/// the settle encodes it to the destination and consumes it.
fn single_export_scratch_path(final_path: &std::path::Path) -> std::path::PathBuf {
    let dir = final_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    let nonce = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default()
    );
    let mut candidate = dir.join(format!(".hirari-single-{nonce}.wav"));
    let mut suffix = 2usize;
    while candidate.exists() {
        candidate = dir.join(format!(".hirari-single-{nonce}_{suffix}.wav"));
        suffix += 1;
    }
    candidate
}

/// What a queue settle decided, for the caption/advance logic in
/// `poll_render`.
struct ExportQueueSettled {
    /// Outcome the poll asked the bridge to record.
    outcome: String,
    /// Outcome the bridge actually recorded for this settle (an
    /// encoder job whose settle encode failed records `failed`
    /// under a `completed` ask). Loudness outcome wording is only
    /// captioned when this is `completed` and the job was removed.
    bridge_outcome: String,
    removed: bool,
    name: String,
    index: usize,
    total: usize,
    completed: usize,
    finished_all: bool,
    output_dir: std::path::PathBuf,
    /// Loudness outcome the bridge encode actually achieved, when
    /// the job normalized (batch 427: returned by the core settle
    /// instead of recomputed measure-only in the poll).
    loudness: Option<hirari_core_bridge::export::LoudnessNormalizeOutcome>,
}

impl HirariAmeApp {
    pub(in crate::ameui) fn audio_export_busy(&self) -> bool {
        self.project_load_request.get().is_some()
            || self.backup_restore_request.get().is_some()
            || self.freeze_track_name.get().is_some()
            || self.audio_export_request.borrow().is_some()
            || self.render_in_place.borrow().is_some()
            || self.audio_export_active.get()
            // Batch 439: a running single-WAV loudness settle keeps
            // the export busy (its caption/file are not final yet).
            || self.single_loudness_settle.borrow().is_some()
            // Batch 440: a running queue WAV settle also owns busy.
            || queue_loudness_settle_with(|slot| slot.is_some())
            || self.stem_export_active.get()
            || self
                .core
                .as_ref()
                .and_then(|core| core.get_bounce_status())
                .is_some_and(|(state, _)| matches!(state, 1 | 2 | 6))
    }

    /// Drops the in-flight single-export scratch file (failure /
    /// cancel paths; the encode wrapper consumes it on settle).
    fn remove_single_export_scratch(&self) {
        if let Some(scratch) = self.audio_export_scratch.get() {
            self.audio_export_scratch.set(None);
            let _ = std::fs::remove_file(scratch);
        }
    }

    /// Settle step for single Mix/Cycle exports in encoder formats
    /// (4-7): encodes the bounce scratch WAV to the chosen
    /// destination through the bridge writers. `Some(Err)` carries
    /// the failure detail for the caption; `None` means "not a
    /// single-codec export" (WAV singles and queue jobs keep their
    /// existing settle paths) or a racing cancel (scratch removed,
    /// caller captions the cancel). `Ok(Some((outcome, target)))`
    /// carries the loudness normalization outcome applied to the
    /// scratch before encoding, so the caller captions the achieved
    /// result exactly like the single-WAV path; `Ok(None)` is a
    /// normalize-off encode.
    fn finish_single_export_encode(
        &self,
        core: &HirariCore,
    ) -> Option<Result<Option<(hirari_core_bridge::export::LoudnessNormalizeOutcome, f32)>, String>>
    {
        let scratch = self.audio_export_scratch.get()?;
        self.audio_export_scratch.set(None);
        let destination = self.audio_export_destination.get()?;
        let format = render_format_for_extension(destination.extension()?.to_str()?)?;
        let (codec, _) = single_export_codec(format)?;
        if self.audio_export_cancelling.get() {
            let _ = std::fs::remove_file(&scratch);
            return None;
        }
        let core_ptr = core as *const HirariCore as usize;
        // Stored export loudness preset: the gain lands on the
        // scratch WAV before encoding, so the encoder and every
        // downstream consumer only ever see the normalized copy. A
        // refusal (silence) fails the export here — no destination
        // file is published unnormalized under a normalized request.
        let mut normalized = None;
        if let Some(preset) = crate::ameui::cards::queue_loudness_preset(core_ptr) {
            let (target, ceiling) = preset.limits();
            match normalize_published_wav_loudness(&scratch, target, ceiling) {
                Ok(outcome) => normalized = Some((outcome, target)),
                Err(error) => {
                    let _ = std::fs::remove_file(&scratch);
                    return Some(Err(format!(
                        "loudness normalize refused: {}",
                        loudness_normalize_refusal(&error)
                    )));
                }
            }
        }
        let bitrate = crate::ameui::cards::queue_lossy_bitrate(core_ptr, format);
        let response: serde_json::Value = serde_json::from_str(&core.encode_single_export_json(
            codec,
            u32::from(bitrate),
            &scratch.to_string_lossy(),
            &destination.to_string_lossy(),
        ))
        .unwrap_or_default();
        if response["ok"].as_bool().unwrap_or(false) {
            Some(Ok(normalized))
        } else {
            let detail = response["error"]
                .as_str()
                .or_else(|| response["code"].as_str())
                .unwrap_or("encoding failed")
                .to_owned();
            Some(Err(detail))
        }
    }

    pub(in crate::ameui) fn choose_audio_export(&self, kind: AudioExportKind) {
        // The Mix/Cycle/Stems buttons stay enabled while the save
        // dialog is open (they disable only on `audio_export_busy`,
        // which excludes it), so this refusal must be reported like
        // the recording and cycle-range refusals below instead of
        // returning silently behind the open dialog.
        if self.save_dialog_open.get() {
            self.render_caption
                .set("Another file dialog is open".to_owned());
            return;
        }
        if self.project_load_request.get().is_some()
            || self.audio_export_busy()
            || self.close_confirm.get()
        {
            return;
        }
        let Some(core) = &self.core else { return };
        self.workspace_screen.set("PROJECT".to_owned());
        self.show_spotlight.set(false);
        self.audio_export_destination.set(None);
        self.audio_export_scratch.set(None);
        self.audio_export_cancelling.set(false);
        if self.recording_active.get() || self.recording_processing.get() {
            self.render_caption
                .set("Finish recording before exporting audio".to_owned());
            return;
        }
        let range = if matches!(kind, AudioExportKind::Cycle) {
            let start = core.beats_to_samples(f64::from(self.cycle_start_beats.get()));
            let end = core.beats_to_samples(f64::from(self.cycle_end_beats.get()));
            if start >= end {
                self.render_caption
                    .set("Set a cycle range before exporting it".to_owned());
                return;
            }
            Some(start..end)
        } else {
            None
        };
        self.audio_export_request.replace(Some(AudioExportRequest {
            kind,
            format: self.export_format.get(),
            tail_seconds: render_tail_seconds(self.export_tail_index.get() as i32),
            range,
        }));
        self.render_caption
            .set("Choosing an export destination…".to_owned());
        let slot = self.audio_export_dialog_result.clone();
        let project_path = self.project_path.borrow();
        let project = project_path.as_deref().map(std::path::Path::new);
        let mut dialog = ame_ui::platform::NativeFileDialog::new();
        if let Some(folder) = project.and_then(std::path::Path::parent) {
            dialog = dialog.set_directory(folder);
        }
        match kind {
            AudioExportKind::Stems => {
                store_dialog_handle(&slot, dialog.pick_folder_handle());
            }
            AudioExportKind::Mix | AudioExportKind::Cycle => {
                let name = project
                    .and_then(std::path::Path::file_stem)
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("Untitled");
                let suffix = if matches!(kind, AudioExportKind::Cycle) {
                    "cycle"
                } else {
                    "mix"
                };
                // Encoder formats (4-7) name/filter by codec: the
                // bounce renders a scratch WAV and the settle
                // encodes it to this destination (see
                // poll_audio_export_dialog).
                let format_code = self.export_format.get();
                let (extension, filter_label) = match single_export_codec(format_code) {
                    Some((_, extension)) => (extension, render_format_label(format_code)),
                    None => ("wav", "WAV audio"),
                };
                let handle = dialog
                    .set_file_name(format!("{name}-{suffix}.{extension}"))
                    .add_filter(filter_label, &[extension])
                    .save_file_handle();
                store_dialog_handle(&slot, handle);
            }
        }
    }

    /// Batch 557: when auto-split is on, separate a finished
    /// WAV bounce into classical stem files beside it and
    /// append the outcome to the render caption. Batch 558
    /// extends coverage to queue jobs and async loudness
    /// settles: callers hook every WAV completion point; the
    /// guards here skip while a loudness settle is pending
    /// (caption still "Normalizing loudness…"), for missing
    /// files, and for non-WAV destinations.
    pub(in crate::ameui) fn maybe_auto_separate_bounce(
        &self,
        core: &HirariCore,
        destination: &std::path::Path,
    ) {
        if !self.export_auto_separate.get() {
            return;
        }
        if self.render_caption.get() == "Normalizing loudness…" {
            return;
        }
        self.auto_separate_finished_bounce(core, destination);
    }

    /// Unconditional core of the auto-split (batch 558):
    /// callers at async/queue completion points invoke this
    /// directly after their outcome caption lands.
    pub(in crate::ameui) fn auto_separate_finished_bounce(
        &self,
        core: &HirariCore,
        destination: &std::path::Path,
    ) {
        if !self.export_auto_separate.get() {
            return;
        }
        if !destination.exists() {
            return;
        }
        let is_wav = destination
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("wav"))
            .unwrap_or(false);
        if !is_wav {
            return;
        }
        let document: serde_json::Value = serde_json::from_str(
            &core.separate_four_stems_diagnostic_json(&destination.to_string_lossy()),
        )
        .unwrap_or_default();
        let caption = self.render_caption.get();
        if document["ok"].as_bool() == Some(true) {
            self.render_caption
                .set(format!("{caption} · stems separated beside it"));
            self.set_transport_feedback(
                "Bounce separated into vocals/drums/bass/other WAVs (classical)".to_owned(),
            );
        } else {
            let error = document["error"].as_str().unwrap_or("unknown error");
            self.render_caption
                .set(format!("{caption} · stem separation failed: {error}"));
        }
    }

    pub(in crate::ameui) fn poll_audio_export_dialog(&self, core: &HirariCore) {
        // FIFO drain (round 9 A1): each drained outcome pairs with
        // at most one pending request, in launch order; an outcome
        // with no request waiting is discarded, as a stray single
        // take was before.
        for outcome in drain_dialog_outcomes(&self.audio_export_dialog_result) {
            let Some(request) = self.audio_export_request.take() else {
                continue;
            };
            let destination = match dialog_picked_path(outcome) {
                Ok(Some(path)) => path,
                Ok(None) => {
                    self.render_caption.set("Export cancelled".to_owned());
                    continue;
                }
                Err(error) => {
                    self.render_caption
                        .set(format!("Could not start export: {error}"));
                    continue;
                }
            };
            let mut destination = destination;
            if !matches!(request.kind, AudioExportKind::Stems) && destination.extension().is_none()
            {
                let extension = single_export_codec(request.format)
                    .map(|(_, extension)| extension)
                    .unwrap_or("wav");
                destination.set_extension(extension);
            }
            self.audio_export_destination.set(Some(destination.clone()));
            // Batch 439: a new export supersedes any in-flight
            // loudness settle from the previous one.
            self.single_loudness_settle.borrow_mut().take();
            if self.recording_active.get() || self.recording_processing.get() {
                self.render_caption
                    .set("Finish recording before exporting audio".to_owned());
                continue;
            }
            if matches!(request.kind, AudioExportKind::Stems) {
                self.start_stem_export(core, &destination, request.format, request.tail_seconds);
                continue;
            }
            // Encoder formats (4-7) bounce to a PCM16 scratch WAV
            // (engine format 0); the settle encodes it to the chosen
            // destination. ffmpeg gates BEFORE the bounce so an
            // absent ffmpeg fails explicitly instead of after a
            // wasted render (queue parity).
            let (bounce_destination, bounce_format) = if let Some((codec, _)) =
                single_export_codec(request.format)
            {
                let gate: serde_json::Value =
                    serde_json::from_str(&core.export_ffmpeg_gate_json(codec)).unwrap_or_default();
                if !gate["ok"].as_bool().unwrap_or(false) {
                    let detail = gate["error"]
                        .as_str()
                        .or_else(|| gate["code"].as_str())
                        .unwrap_or("ffmpeg is required for this export format");
                    self.render_caption.set(format!("Export failed: {detail}"));
                    continue;
                }
                let scratch = single_export_scratch_path(&destination);
                self.audio_export_scratch.set(Some(scratch.clone()));
                (scratch, 0)
            } else {
                (destination.clone(), request.format)
            };
            match core.queue_audio_export(
                &bounce_destination,
                bounce_format,
                request.range,
                request.tail_seconds,
            ) {
                Ok(()) => {
                    self.audio_export_active.set(true);
                    self.render_caption
                        .set(format!("{} export queued", range_label(request.kind)));
                }
                Err(error) => self
                    .render_caption
                    .set(format!("Could not start export: {error}")),
            }
        }
    }

    fn start_stem_export(
        &self,
        core: &HirariCore,
        directory: &std::path::Path,
        format: u32,
        tail: f32,
    ) {
        let Some(directory) = directory.to_str() else {
            self.render_caption
                .set("The output folder must be valid UTF-8".to_owned());
            return;
        };
        let core_ptr = core as *const HirariCore as usize;
        // A fresh batch supersedes any stale encode context for this
        // core (keyed address reuse / an earlier aborted batch).
        clear_stem_encode_run(core_ptr);
        // Encoder formats (4-7) render the stem batch at PCM16 WAV
        // (format 0: core names stems `.wav` regardless of the batch
        // format and settle validates WAV), then each stem WAV is
        // encoded to the chosen codec at batch Complete. ffmpeg gates
        // BEFORE the batch so an absent ffmpeg fails explicitly
        // instead of after a wasted render (queue / single parity);
        // WAV-family codes 0-3 keep today's exact path.
        let encoder = single_export_codec(format);
        if let Some((codec, _)) = encoder {
            if let Some(detail) = ffmpeg_gate_failure(core, codec) {
                self.render_caption
                    .set(format!("Stem export failed: {detail}"));
                return;
            }
        }
        let prepare_format = if encoder.is_some() { 0 } else { format };
        let prepared = core.stem_batch_prepare(directory, prepare_format, &[], tail, false, true);
        if let Some(reason) = prepare_rejected(&prepared) {
            self.render_caption.set(reason);
        } else {
            if let Some((codec, extension)) = encoder {
                let bitrate = crate::ameui::cards::queue_lossy_bitrate(core_ptr, format);
                arm_stem_encode_run(core_ptr, codec, extension, u32::from(bitrate));
            }
            self.queue_next_stem(core, "Stem export started".to_owned());
        }
    }

    /// One settle-encode tick for an encoder-format stems batch:
    /// encodes the front pending stem WAV to its codec destination
    /// (consuming the WAV) and captions progress per stem. Returns
    /// true when an encode-phase tick ran (the caller then skips the
    /// bounce match for this poll — the batch itself is Complete, so
    /// no bounce state may be settled again). Cancel stops the
    /// queue: already-encoded stems stay, remaining WAV stems stay
    /// as-is. An encode failure stops the queue the same way (the
    /// failed stem's WAV is consumed by the encode wrapper and its
    /// partial destination removed there), captioning stem + detail.
    fn drive_stem_encode(&mut self, core: &HirariCore) -> bool {
        let core_ptr = core as *const HirariCore as usize;
        let Some((wav, codec, extension, bitrate, index, total)) = stem_encode_run_with(|slot| {
            let run = slot.as_ref()?;
            if run.core_ptr != core_ptr {
                return None;
            }
            let wav = run.pending.front()?.clone();
            Some((
                wav,
                run.codec,
                run.extension,
                run.bitrate_kbps,
                run.encoded + 1,
                run.total,
            ))
        }) else {
            return false;
        };
        if self.audio_export_cancelling.get() {
            clear_stem_encode_run(core_ptr);
            self.stem_export_active.set(false);
            self.audio_export_cancelling.set(false);
            self.render_caption.set("Export cancelled".to_owned());
            return true;
        }
        let destination = stem_encode_destination(&wav, extension);
        self.render_caption
            .set(stem_encode_progress_caption(index, total, &wav));
        let response: serde_json::Value = serde_json::from_str(&core.encode_single_export_json(
            codec,
            bitrate,
            &wav.to_string_lossy(),
            &destination.to_string_lossy(),
        ))
        .unwrap_or_default();
        if response["ok"].as_bool().unwrap_or(false) {
            let mut finished_total = None;
            stem_encode_run_with(|slot| {
                if let Some(run) = slot.as_mut() {
                    if run.core_ptr == core_ptr && run.pending.front() == Some(&wav) {
                        run.pending.pop_front();
                        run.encoded += 1;
                        if run.pending.is_empty() {
                            finished_total = Some(run.total);
                        }
                    }
                }
                if finished_total.is_some() {
                    *slot = None;
                }
            });
            if let Some(total) = finished_total {
                self.stem_export_active.set(false);
                self.audio_export_cancelling.set(false);
                let message = format!("Exported {total} stems");
                self.render_caption.set(message.clone());
                self.set_transport_feedback(message);
            }
        } else {
            let detail = response["error"]
                .as_str()
                .or_else(|| response["code"].as_str())
                .unwrap_or("encoding failed");
            clear_stem_encode_run(core_ptr);
            self.stem_export_active.set(false);
            self.audio_export_cancelling.set(false);
            self.render_caption
                .set(stem_encode_failure_caption(&wav, detail));
        }
        true
    }

    pub(in crate::ameui) fn queue_next_stem(&self, core: &HirariCore, caption: String) {
        match stem_step(&core.stem_batch_next()) {
            StemStep::Ready { output, format, .. } if kick_stem(core, &output, format) => {
                self.stem_export_active.set(true);
                self.render_caption.set(caption);
            }
            step => {
                core.stem_batch_abort();
                clear_stem_encode_run(core as *const HirariCore as usize);
                self.stem_export_active.set(false);
                let reason = match step {
                    StemStep::Failed(reason) => reason,
                    StemStep::Ready { output, .. } => {
                        format!("Could not queue {}", output.display())
                    }
                    _ => "Stem export queue is invalid".to_owned(),
                };
                self.render_caption.set(reason);
            }
        }
    }

    /// Arms a queue run for the folder the RUN QUEUE dialog picked.
    /// No-op while a job from an earlier run is still in flight: that
    /// run keeps its own folder and the new pick is dropped, rather
    /// than orphaning the in-flight job's settle. Returns false when
    /// the pick was dropped.
    pub(in crate::ameui) fn begin_export_queue_run(
        &self,
        core: &HirariCore,
        output_dir: std::path::PathBuf,
        total: usize,
    ) -> bool {
        let ptr = core as *const HirariCore as usize;
        let mut armed = false;
        export_queue_run_with(|slot| {
            let in_flight = slot
                .as_ref()
                .is_some_and(|run| run.core_ptr == ptr && run.current_name.is_some());
            if !in_flight {
                *slot = Some(ExportQueueRun {
                    core_ptr: ptr,
                    output_dir,
                    total,
                    completed: 0,
                    current_name: None,
                    current_destination: None,
                });
                armed = true;
            }
        });
        armed
    }

    /// The in-flight queue-job caption prefix (`Exporting queue job
    /// i/N: name`) for `core`, if a queue job is on the worker.
    fn export_queue_progress_prefix(&self, core: &HirariCore) -> Option<String> {
        let ptr = core as *const HirariCore as usize;
        export_queue_run_with(|slot| {
            let run = slot.as_ref()?;
            if run.core_ptr != ptr {
                return None;
            }
            let name = run.current_name.as_ref()?;
            Some(format!(
                "Exporting queue job {}/{}: {}",
                run.completed + 1,
                run.total,
                name
            ))
        })
    }

    /// Settles the in-flight queue job on the bridge (completed drops
    /// exactly that front job; failed/cancelled drop it and stop the
    /// run) and clears the run context on every stop condition. Starts
    /// nothing itself — the next job is started by
    /// `drive_export_queue` at the end of the same poll.
    fn settle_export_queue_job(
        &mut self,
        core: &HirariCore,
        outcome: &str,
        error: Option<String>,
    ) -> Option<ExportQueueSettled> {
        let ptr = core as *const HirariCore as usize;
        let (name, total, completed_before, output_dir) = export_queue_run_with(|slot| {
            let run = slot.as_ref()?;
            if run.core_ptr != ptr {
                return None;
            }
            let name = run.current_name.clone()?;
            Some((name, run.total, run.completed, run.output_dir.clone()))
        })?;
        let response: serde_json::Value = serde_json::from_str(&core.finish_export_queue_job_json(
            &name,
            outcome,
            error.as_deref(),
        ))
        .unwrap_or_default();
        let removed = response["removed"].as_bool().unwrap_or(false);
        let loudness = response["loudness"].as_object().and_then(|value| {
            Some(hirari_core_bridge::export::LoudnessNormalizeOutcome {
                applied_db: value["applied_db"].as_f64()? as f32,
                achieved_lufs: value["achieved_lufs"].as_f64().map(|v| v as f32),
                ceiling_capped: value["ceiling_capped"].as_bool().unwrap_or(false),
                peak_normalized_fallback: value["peak_normalized_fallback"]
                    .as_bool()
                    .unwrap_or(false),
                ceiling_dbtp: value["ceiling_dbtp"].as_f64().unwrap_or(0.0) as f32,
            })
        });
        let bridge_outcome = response["outcome"].as_str().unwrap_or(outcome).to_owned();
        let queued_after = response["queued"].as_u64().unwrap_or(0) as usize;
        let completed = completed_before + usize::from(outcome == "completed" && removed);
        let finished_all = outcome == "completed" && removed && queued_after == 0;
        let stop = outcome != "completed" || finished_all || !removed;
        export_queue_run_with(|slot| {
            let clear = match slot.as_mut() {
                Some(run) if run.core_ptr == ptr => {
                    run.completed = completed;
                    run.current_name = None;
                    run.current_destination = None;
                    stop
                }
                _ => false,
            };
            if clear {
                *slot = None;
            }
        });
        Some(ExportQueueSettled {
            loudness,
            outcome: outcome.to_owned(),
            bridge_outcome,
            removed,
            name,
            index: completed_before + 1,
            total,
            completed,
            finished_all,
            output_dir,
        })
    }

    /// Starts the next queue job when no bounce is active. Called from
    /// the export-queue drain in `poll_engine` and at the end of
    /// `poll_render` (so a settle advances the queue in the same poll
    /// the settle was observed in). The bridge start only enqueues on
    /// the render worker — this returns as soon as the job is queued,
    /// never when it is rendered.
    pub(in crate::ameui) fn drive_export_queue(&mut self, core: &HirariCore) {
        if self.audio_export_active.get() || self.stem_export_active.get() {
            return;
        }
        // Batch 440: never start the next job while a queue WAV
        // settle thread owns the current job's file.
        if queue_loudness_settle_with(|slot| slot.is_some()) {
            return;
        }
        // Another bounce (stem batch, render-in-place, …) owns the
        // worker; retry next poll instead of treating the bridge's
        // bounce_busy refusal as a queue failure.
        if core
            .bounce_snapshot()
            .is_some_and(|snapshot| matches!(snapshot.state, 1 | 2 | 6))
        {
            return;
        }
        let ptr = core as *const HirariCore as usize;
        let Some((output_dir, total, completed)) = export_queue_run_with(|slot| {
            let run = slot.as_ref()?;
            if run.core_ptr != ptr || run.current_name.is_some() {
                return None;
            }
            Some((run.output_dir.clone(), run.total, run.completed))
        }) else {
            return;
        };
        let response: serde_json::Value = serde_json::from_str(
            &core.start_next_export_queue_job_json(&output_dir.to_string_lossy()),
        )
        .unwrap_or_default();
        if response["ok"].as_bool() == Some(true) && response["started"].as_bool() == Some(true) {
            let name = response["name"].as_str().unwrap_or_default().to_owned();
            let destination = response["destination"]
                .as_str()
                .map(std::path::PathBuf::from);
            export_queue_run_with(|slot| {
                if let Some(run) = slot.as_mut() {
                    if run.core_ptr == ptr {
                        run.current_name = Some(name.clone());
                        run.current_destination = destination.clone();
                    }
                }
            });
            if let Some(destination) = destination {
                self.audio_export_destination.set(Some(destination));
            }
            self.audio_export_active.set(true);
            self.audio_export_cancelling.set(false);
            self.render_caption.set(format!(
                "Exporting queue job {}/{}: {}",
                completed + 1,
                total,
                name
            ));
        } else if response["ok"].as_bool() == Some(true) {
            // Queue drained underneath the run (or a zero-job run):
            // finish with the count confirmed this run.
            export_queue_run_with(|slot| *slot = None);
            let message = format!(
                "Export queue finished: {completed} file(s) in {}",
                output_dir.display()
            );
            self.render_caption.set(message.clone());
            self.set_transport_feedback(message);
        } else {
            // Pre-start failure (codec, filename, destination): the
            // job stays queued on the bridge; stop this run here.
            export_queue_run_with(|slot| *slot = None);
            let detail = response["error"]
                .as_str()
                .or_else(|| response["code"].as_str())
                .unwrap_or("rejected");
            let message = format!("Export queue failed: {detail}");
            self.render_caption.set(message.clone());
            self.set_transport_feedback(message);
        }
    }

    pub(in crate::ameui) fn cancel_audio_export(&self) {
        let Some(core) = &self.core else { return };
        let stems = self.stem_export_active.get();
        if self
            .render_in_place
            .borrow()
            .as_ref()
            .is_some_and(|job| job.decoding.is_some())
        {
            self.audio_export_cancelling.set(true);
            self.set_transport_feedback("Cancelling render in place…".to_owned());
            return;
        }
        if self.audio_export_active.get() || stems {
            // A pending stem-encode queue also accepts the cancel:
            // the bounce is already Complete there, so `drive_stem_encode`
            // observes `audio_export_cancelling` and stops encoding.
            let stem_encoding = stem_encode_pending_for(std::rc::Rc::as_ptr(core) as usize);
            if core.cancel_render()
                || stem_encoding
                || (stems
                    && core
                        .get_bounce_status()
                        .is_some_and(|(state, _)| state == 3))
            {
                self.audio_export_cancelling.set(true);
                self.render_caption.set("Cancelling export…".to_owned());
                if self.render_in_place.borrow().is_some() {
                    self.set_transport_feedback("Cancelling render in place…".to_owned());
                }
            } else {
                self.set_transport_feedback("Export could not be cancelled".to_owned());
            }
        }
    }

    /// Spawns the single-WAV loudness settle thread for a finished
    /// bounce (batch 439). Returns false for encoder formats (their
    /// settle encodes the scratch in-poll and must not race this
    /// thread on the destination file) — the caller then runs the
    /// historical synchronous settle.
    pub(in crate::ameui) fn try_spawn_single_wav_loudness_settle(
        &self,
        destination: std::path::PathBuf,
        target_lufs: f32,
        ceiling_dbtp: f32,
    ) -> bool {
        if single_export_codec(self.export_format.get()).is_some() {
            return false;
        }
        let generation = self.single_loudness_generation.get() + 1;
        self.single_loudness_generation.set(generation);
        let receiver = spawn_single_wav_loudness_settle(destination, target_lufs, ceiling_dbtp);
        *self.single_loudness_settle.borrow_mut() = Some((generation, receiver));
        true
    }

    /// Settles the queue job whose WAV loudness settle thread has
    /// finished (batch 440): applies the same decision the
    /// synchronous settle did (Normalized → completed + suffix;
    /// Refused → remove file + failed; Skipped → completed +
    /// suffix) and advances the queue. `harvest` is the finished
    /// thread result (`None` = still running: the poll stays in
    /// the normalizing caption and the queue does not advance).
    fn settle_queue_after_loudness(
        &mut self,
        core: &HirariCore,
        harvest: Option<
            Result<hirari_core_bridge::export::LoudnessNormalizeOutcome, (bool, String)>,
        >,
        queue_target: Option<f32>,
    ) {
        let Some(harvest) = harvest else {
            return;
        };
        let core_ptr = core as *const HirariCore as usize;
        let Some((name, Some(destination))) = export_queue_current_run(core_ptr) else {
            return;
        };
        let mut queue_loudness: Option<(
            hirari_core_bridge::export::LoudnessNormalizeOutcome,
            f32,
        )> = None;
        let mut queue_normalize_failure: Option<String> = None;
        let mut queue_normalize_skipped: Option<String> = None;
        let target = queue_target.unwrap_or_default();
        match harvest {
            Ok(outcome) => queue_loudness = Some((outcome, target)),
            Err((true, detail)) => {
                let _ = std::fs::remove_file(&destination);
                queue_normalize_failure =
                    Some(format!("loudness normalize refused for {name}: {detail}"));
            }
            Err((false, detail)) => {
                queue_normalize_skipped = Some(format!("loudness normalize skipped: {detail}"));
            }
        }
        let queue_outcome = if queue_normalize_failure.is_some() {
            "failed"
        } else if self.audio_export_cancelling.get() {
            "cancelled"
        } else {
            "completed"
        };
        if let Some(settled) =
            self.settle_export_queue_job(core, queue_outcome, queue_normalize_failure.clone())
        {
            // Batch 558: auto-split the finished async-settled
            // queue job's WAV beside it.
            if settled.outcome == "completed" {
                self.auto_separate_finished_bounce(core, &destination);
            }
            if let Some(message) = &queue_normalize_failure {
                let caption = format!("Export queue failed: {message}");
                self.render_caption.set(caption.clone());
                self.set_transport_feedback(caption);
            } else if settled.outcome == "cancelled" {
                self.render_caption.set("Export cancelled".to_owned());
            } else {
                let suffix =
                    if settled.removed && settled.bridge_outcome == "completed" {
                        queue_loudness
                            .as_ref()
                            .map(|(outcome, target)| loudness_outcome_suffix(outcome, *target))
                            .or_else(|| queue_normalize_skipped.clone())
                            .or_else(|| {
                                settled.loudness.as_ref().zip(queue_target).map(
                                    |(outcome, target)| loudness_outcome_suffix(outcome, target),
                                )
                            })
                    } else {
                        None
                    };
                if settled.finished_all {
                    let message = queue_finished_caption(
                        settled.completed,
                        &settled.output_dir,
                        suffix.as_deref(),
                    );
                    self.render_caption.set(message.clone());
                    self.set_transport_feedback(message);
                } else {
                    let caption = queue_job_completed_caption(
                        settled.index,
                        settled.total,
                        &settled.name,
                        suffix.as_deref(),
                    );
                    if suffix.is_some() {
                        self.set_transport_feedback(caption.clone());
                    }
                    self.render_caption.set(caption);
                }
            }
        }
        self.drive_export_queue(core);
    }

    /// Harvests the single-WAV loudness settle thread (batch 439).
    /// True while a settle owns this poll tick: pending captions
    /// "Normalizing loudness…", finished captions the outcome (or
    /// the silent removal) exactly as the synchronous settle did.
    /// A cancel clears the slot and captions the cancellation; the
    /// detached thread may still finish its rewrite, but its
    /// result is discarded.
    /// Harvests an in-flight queue WAV loudness settle thread
    /// (batch 440). Returns `Some(result)` when the thread has
    /// finished and the run context still names this job on this
    /// core; `None` while pending (captioned as normalizing) or
    /// when no settle is in flight / the job moved on (discarded).
    pub(in crate::ameui) fn drive_queue_wav_loudness_settle(
        &self,
        core: &HirariCore,
    ) -> Option<Option<Result<hirari_core_bridge::export::LoudnessNormalizeOutcome, (bool, String)>>>
    {
        let core_ptr = core as *const HirariCore as usize;
        // A cancel owns the job now: discard the settle thread's
        // result (its rewrite may still land; the job settles
        // cancelled through the state-5 path, never from here).
        if self.audio_export_cancelling.get() {
            queue_loudness_settle_with(|slot| {
                if slot.as_ref().is_some_and(|run| run.core_ptr == core_ptr) {
                    *slot = None;
                }
            });
            return None;
        }
        let received = queue_loudness_settle_with(|slot| {
            let run = slot.as_ref()?;
            if run.core_ptr != core_ptr {
                return None;
            }
            // A run context naming a different job (or none) means
            // this settle is stale: drop it without harvesting.
            let current = export_queue_run_with(|run_slot| {
                run_slot
                    .as_ref()
                    .filter(|queue_run| queue_run.core_ptr == core_ptr)
                    .and_then(|queue_run| queue_run.current_name.clone())
            });
            if current.as_deref() != Some(run.name.as_str()) {
                *slot = None;
                return None;
            }
            match run.receiver.try_recv() {
                Ok(result) => {
                    *slot = None;
                    Some(Some(result))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => Some(None),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    *slot = None;
                    Some(Some(Err((false, "worker lost".to_owned()))))
                }
            }
        })?;
        if received.is_none() {
            self.render_caption.set("Normalizing loudness…".to_owned());
        }
        Some(received)
    }

    pub(in crate::ameui) fn drive_single_wav_loudness_settle(
        &self,
        core: &std::rc::Rc<HirariCore>,
    ) -> bool {
        let pending = {
            let slot = self.single_loudness_settle.borrow();
            slot.as_ref()
                .map(|(generation, receiver)| (*generation, receiver.try_recv()))
        };
        let Some((generation, received)) = pending else {
            return false;
        };
        if self.audio_export_cancelling.get() {
            self.single_loudness_settle.borrow_mut().take();
            self.render_caption.set("Export cancelled".to_owned());
            return true;
        }
        match received {
            Ok(result) => {
                self.single_loudness_settle.borrow_mut().take();
                if generation == self.single_loudness_generation.get() {
                    let core_ptr = std::rc::Rc::as_ptr(core) as usize;
                    if let (Some(preset), Some(destination)) = (
                        crate::ameui::cards::queue_loudness_preset(core_ptr),
                        self.audio_export_destination.get(),
                    ) {
                        let caption =
                            single_wav_settle_caption(&result, &destination, preset.limits().0);
                        self.render_caption.set(caption);
                        // Batch 558: auto-split the normalized
                        // file now that the async settle landed.
                        if destination.exists() {
                            self.auto_separate_finished_bounce(core, &destination);
                        }
                    }
                }
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.render_caption.set("Normalizing loudness…".to_owned());
                true
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.single_loudness_settle.borrow_mut().take();
                self.render_caption
                    .set("Export failed: loudness normalize skipped: worker lost".to_owned());
                true
            }
        }
    }

    pub(in crate::ameui) fn poll_render(&mut self) {
        self.poll_render_in_place_import();
        let stems = self.stem_export_active.get();
        // Batch 439: an in-flight loudness settle keeps the poll
        // alive after the bounce flags clear (harvested below).
        if !stems
            && !self.audio_export_active.get()
            && self.single_loudness_settle.borrow().is_none()
            && queue_loudness_settle_with(|slot| slot.is_none())
        {
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let core_ptr = std::rc::Rc::as_ptr(&core) as usize;
        // Encoder-format stems settle phase: the batch is Complete and
        // pending WAV stems encode one per tick. This runs before the
        // bounce match (which would try to settle the finished batch
        // again) and needs no live bounce snapshot.
        if self.drive_stem_encode(&core) {
            return;
        }
        // Batch 439: harvest a finished single-WAV loudness settle
        // (or keep captioning its pending state) before the bounce
        // match — by now the bounce itself is already terminal, so
        // the settle's caption is the export's final word.
        if self.drive_single_wav_loudness_settle(&core) {
            return;
        }
        // Batch 440: harvest an in-flight queue WAV settle before
        // drive_export_queue below can start the next job. A
        // still-running settle owns this poll tick (normalizing
        // caption already set); a finished one settles the job.
        if let Some(harvest) = self.drive_queue_wav_loudness_settle(&core) {
            let queue_target = export_queue_current_run(core_ptr)
                .and_then(|(name, _)| export_queue_job_loudness(&core, &name))
                .map(|job| job.target_lufs);
            self.settle_queue_after_loudness(&core, harvest, queue_target);
            return;
        }
        let Some(snapshot) = core.bounce_snapshot() else {
            return;
        };
        if self.render_in_place.borrow().is_some() && matches!(snapshot.state, 3..=5) {
            self.finish_render_in_place_bounce(&core, snapshot.state == 3);
            return;
        }
        match snapshot.state {
            3 if stems => match stem_step(&core.stem_batch_settle(true)) {
                StemStep::StemDone { .. } if self.audio_export_cancelling.get() => {
                    core.stem_batch_abort();
                    clear_stem_encode_run(core_ptr);
                    self.stem_export_active.set(false);
                    self.render_caption.set("Export cancelled".to_owned());
                }
                StemStep::StemDone { rendered, total } => self.queue_next_stem(
                    &core,
                    format!("Exported stem {rendered} of {total} · Next queued"),
                ),
                StemStep::Complete { outputs, .. } => {
                    if self.audio_export_cancelling.get() {
                        // The batch has already settled, so a cancellation
                        // that landed during the final stem only changes
                        // the caption (encoder stems likewise stay WAV,
                        // unencoded).
                        clear_stem_encode_run(core_ptr);
                        self.stem_export_active.set(false);
                        self.render_caption.set("Export cancelled".to_owned());
                    } else if seed_stem_encode_run(
                        core_ptr,
                        outputs
                            .iter()
                            .map(|output| std::path::PathBuf::from(output.as_str()))
                            .collect(),
                    ) {
                        // Encoder-format batch: keep the stem-active
                        // flag (busy/cancel surface) and encode one
                        // stem per poll tick, starting with this tick.
                        self.stem_export_active.set(true);
                        self.drive_stem_encode(&core);
                    } else {
                        clear_stem_encode_run(core_ptr);
                        self.stem_export_active.set(false);
                        self.render_caption
                            .set(format!("Exported {} stems", outputs.len()));
                    }
                }
                step => {
                    core.stem_batch_abort();
                    clear_stem_encode_run(core_ptr);
                    self.stem_export_active.set(false);
                    self.render_caption.set(match step {
                        StemStep::Failed(reason) => reason,
                        _ => "Stem export reported an unexpected result".to_owned(),
                    });
                }
            },
            3 => {
                self.audio_export_active.set(false);
                // Queue job settled successfully (or finished despite a
                // racing cancel, mirroring the single-export caption):
                // confirm exactly that job on the bridge. A completed
                // run reports the finished count; a mid-queue settle
                // captions the done job and the drive below starts the
                // next one.
                // WAV queue jobs bounce straight to their destination;
                // a normalize job takes its loudness gain on that
                // published file now, before the job is confirmed.
                // Only the true silence refusal removes the
                // unnormalized file and settles the job as failed
                // (see `queue_wav_loudness_settle`); decode-capacity /
                // IO / format errors keep the published file, settle
                // the job completed, and caption the honest
                // skipped-normalize suffix — single-WAV parity, no
                // deleting a successfully bounced programme. Non-WAV
                // jobs normalize inside their settle encode (core)
                // and the bridge returns the achieved outcome on the
                // settle response (batch 427), captioned below from
                // `settled.loudness`. Either way a
                // successful normalize's outcome is captioned on the
                // job completion status below (reached /
                // ceiling-capped / unmeasured fallback, like the
                // single-WAV caption); normalize-off jobs caption
                // exactly as before.
                let mut queue_normalize_failure: Option<String> = None;
                let mut queue_loudness: Option<(
                    hirari_core_bridge::export::LoudnessNormalizeOutcome,
                    f32,
                )> = None;
                let mut queue_normalize_skipped: Option<String> = None;
                let mut queue_target: Option<f32> = None;
                let mut queue_destination: Option<std::path::PathBuf> = None;
                if !self.audio_export_cancelling.get() {
                    if let Some((name, Some(destination))) = export_queue_current_run(core_ptr) {
                        queue_destination = Some(destination.clone());
                        if let Some(job) = export_queue_job_loudness(&core, &name) {
                            let target = job.target_lufs;
                            queue_target = Some(target);
                            if job.codec == "WAV" {
                                let ceiling =
                                    hirari_core_bridge::export::loudness_ceiling_for_target(target);
                                // Batch 440: the WAV normalize runs
                                // on a worker thread; this tick only
                                // spawns it (captioned normalizing).
                                // The job settles from the thread
                                // result in settle_queue_after_loudness
                                // — same decisions, off the poll thread.
                                queue_loudness_settle_with(|slot| {
                                    *slot = Some(QueueLoudnessSettleRun {
                                        core_ptr,
                                        name: name.clone(),
                                        receiver: spawn_queue_wav_loudness_settle(
                                            destination.clone(),
                                            target,
                                            ceiling,
                                        ),
                                    });
                                });
                                self.render_caption.set("Normalizing loudness…".to_owned());
                                return;
                                #[allow(unreachable_code)]
                                match queue_wav_loudness_settle(
                                    &name,
                                    normalize_published_wav_loudness(&destination, target, ceiling),
                                ) {
                                    QueueWavLoudnessSettle::Normalized(outcome) => {
                                        queue_loudness = Some((outcome, target))
                                    }
                                    QueueWavLoudnessSettle::Refused { message } => {
                                        let _ = std::fs::remove_file(&destination);
                                        queue_normalize_failure = Some(message);
                                    }
                                    QueueWavLoudnessSettle::Skipped { suffix } => {
                                        // Keep the published file and
                                        // settle completed below; the
                                        // skipped suffix is captioned
                                        // only on a confirmed completion.
                                        queue_normalize_skipped = Some(suffix);
                                    }
                                }
                            }
                            // Non-WAV jobs: the loudness outcome rides the
                            // settle response (batch 427) and is captioned
                            // from `settled.loudness` below — no measure-only
                            // recompute from the scratch anymore.
                        }
                    }
                }
                let queue_outcome = if queue_normalize_failure.is_some() {
                    "failed"
                } else if self.audio_export_cancelling.get() {
                    "cancelled"
                } else {
                    "completed"
                };
                if let Some(settled) = self.settle_export_queue_job(
                    &core,
                    queue_outcome,
                    queue_normalize_failure.clone(),
                ) {
                    // Batch 558: auto-split the finished queue
                    // job's WAV beside it.
                    if settled.outcome == "completed" {
                        if let Some(destination) = &queue_destination {
                            self.auto_separate_finished_bounce(&core, destination);
                        }
                    }
                    if let Some(message) = &queue_normalize_failure {
                        let caption = format!("Export queue failed: {message}");
                        self.render_caption.set(caption.clone());
                        self.set_transport_feedback(caption);
                    } else if settled.outcome == "cancelled" {
                        self.render_caption.set("Export cancelled".to_owned());
                    } else {
                        // The loudness outcome is captioned only when
                        // the bridge confirmed this job completed
                        // (an encoder settle-encode failure records
                        // `failed` on the bridge and must not gain a
                        // success outcome claim).
                        let suffix = if settled.removed && settled.bridge_outcome == "completed" {
                            queue_loudness
                                .as_ref()
                                .map(|(outcome, target)| loudness_outcome_suffix(outcome, *target))
                                .or_else(|| queue_normalize_skipped.clone())
                                .or_else(|| {
                                    settled.loudness.as_ref().zip(queue_target).map(
                                        |(outcome, target)| {
                                            loudness_outcome_suffix(outcome, target)
                                        },
                                    )
                                })
                        } else {
                            None
                        };
                        if settled.finished_all {
                            let message = queue_finished_caption(
                                settled.completed,
                                &settled.output_dir,
                                suffix.as_deref(),
                            );
                            self.render_caption.set(message.clone());
                            self.set_transport_feedback(message);
                        } else {
                            let caption = queue_job_completed_caption(
                                settled.index,
                                settled.total,
                                &settled.name,
                                suffix.as_deref(),
                            );
                            // The drive below replaces the render
                            // caption with the next job's progress in
                            // this same poll; a completed normalized
                            // job also surfaces its outcome on the
                            // transport feedback so it stays visible.
                            if suffix.is_some() {
                                self.set_transport_feedback(caption.clone());
                            }
                            self.render_caption.set(caption);
                        }
                    }
                } else if let Some(encoded) = self.finish_single_export_encode(&core) {
                    // Single encoder-format export: the bounce just
                    // finished into scratch; encode it to the chosen
                    // destination now (consuming the scratch either
                    // way) and caption from the encode outcome — a
                    // failed encode is never reported as exported.
                    match encoded {
                        Ok(Some((outcome, target))) => self
                            .render_caption
                            .set(loudness_normalized_caption(&outcome, target)),
                        Ok(None) => self.render_caption.set("Audio exported".to_owned()),
                        Err(detail) => self.render_caption.set(format!("Export failed: {detail}")),
                    }
                } else if self.audio_export_cancelling.get() {
                    self.render_caption.set("Export cancelled".to_owned());
                } else {
                    // Single WAV-family bounce (formats 0-3 bounce
                    // straight to the destination): the stored
                    // export loudness preset, when selected, takes
                    // its gain on the published file now. Silence
                    // refuses honestly — the unnormalized file is
                    // removed rather than reported as the normalized
                    // export the user asked for. A destination the
                    // decoder cannot re-read (e.g. WAVE64) keeps its
                    // bounce and captions the skip instead. Success
                    // captions from the achieved outcome (reached /
                    // ceiling-capped / unmeasured fallback) so a
                    // capped or unmeasured programme never claims
                    // the LUFS target was reached — and on this
                    // single-WAV path the outcome's achieved loudness
                    // is remeasured on the gained samples (see
                    // `normalize_published_wav_loudness_measured`),
                    // not the integrated+applied estimate.
                    let caption = match (
                        crate::ameui::cards::queue_loudness_preset(core_ptr),
                        self.audio_export_destination.get(),
                    ) {
                        (Some(preset), Some(destination)) => {
                            let (target, ceiling) = preset.limits();
                            // Batch 439: the measured settle runs on a
                            // worker thread (this tick captions the
                            // pending state; the harvest captions the
                            // outcome). Encoder formats never spawn —
                            // their in-poll settle owns the destination
                            // file — and keep the synchronous path.
                            if self.try_spawn_single_wav_loudness_settle(
                                destination.clone(),
                                target,
                                ceiling,
                            ) {
                                "Normalizing loudness…".to_owned()
                            } else {
                                match normalize_published_wav_loudness_measured(
                                    &destination,
                                    target,
                                    ceiling,
                                ) {
                                    Ok(outcome) => loudness_normalized_caption(&outcome, target),
                                    Err(
                                        hirari_core_bridge::export::WavExportError::SilentBuffer,
                                    ) => {
                                        let _ = std::fs::remove_file(&destination);
                                        "Export failed: loudness normalize refused — silent \
                                         programme has no loudness to normalize"
                                            .to_owned()
                                    }
                                    Err(error) => format!(
                                        "Audio exported (loudness normalize skipped: {})",
                                        loudness_normalize_refusal(&error)
                                    ),
                                }
                            }
                        }
                        _ => "Audio exported".to_owned(),
                    };
                    self.render_caption.set(caption);
                    // Batch 557: opt-in classical stem split of
                    // the just-published WAV bounce.
                    if let Some(destination) = self.audio_export_destination.get() {
                        self.maybe_auto_separate_bounce(&core, &destination);
                    }
                }
            }
            4 => {
                let reason = core
                    .audio_export_failure()
                    .unwrap_or("The audio engine could not render the export");
                // A queue job's destination is chosen by the bridge and
                // a partial publish there is not the single-export
                // "file already exists" story, so queue failures keep
                // the bare engine reason.
                let queue_job = !stems && self.export_queue_progress_prefix(&core).is_some();
                let message = if stems {
                    match stem_step(&core.stem_batch_settle(false)) {
                        StemStep::Failed(detail) => format!("{reason} · {detail}"),
                        _ => reason.to_owned(),
                    }
                } else if queue_job {
                    reason.to_owned()
                } else if self
                    .audio_export_destination
                    .get()
                    .is_some_and(|path| std::fs::symlink_metadata(path).is_ok())
                {
                    format!("{reason}. A file already exists at the destination.")
                } else {
                    reason.to_owned()
                };
                self.audio_export_active.set(false);
                self.stem_export_active.set(false);
                if stems {
                    clear_stem_encode_run(core_ptr);
                }
                // A failed single-codec bounce leaves its scratch WAV
                // behind (queue scratches are bridge-owned and this
                // cell is None for queue jobs, so this is a no-op
                // there).
                self.remove_single_export_scratch();
                // Queue failure: drop the failed job on the bridge,
                // record the same message as its last_error, and stop
                // the run with the remaining jobs still queued.
                if self
                    .settle_export_queue_job(&core, "failed", Some(message.clone()))
                    .is_some()
                {
                    let caption = format!("Export queue failed: {message}");
                    self.render_caption.set(caption.clone());
                    self.set_transport_feedback(caption);
                } else {
                    self.render_caption.set(format!("Export failed: {message}"));
                }
            }
            5 => {
                if stems {
                    core.stem_batch_abort();
                    clear_stem_encode_run(core_ptr);
                }
                self.audio_export_active.set(false);
                self.stem_export_active.set(false);
                self.remove_single_export_scratch();
                // Cancelled queue job: drop exactly that job on the
                // bridge and stop the run; later jobs stay queued.
                let _ = self.settle_export_queue_job(&core, "cancelled", None);
                self.render_caption.set("Export cancelled".to_owned());
            }
            1 | 2 if !self.audio_export_cancelling.get() => {
                // Queue jobs keep their per-job caption through the
                // render, with the bounce percentage appended.
                let queue_prefix = self.export_queue_progress_prefix(&core);
                if snapshot.progress_available {
                    let percent = snapshot.progress * 100.0;
                    let message = if let Some((rendered, total)) = core.stem_batch_progress() {
                        format!("Rendering stem {} of {total} · {percent:.0}%", rendered + 1)
                    } else if let Some(prefix) = &queue_prefix {
                        format!("{prefix} · Rendering {percent:.0}%")
                    } else {
                        format!("Rendering {percent:.0}%")
                    };
                    self.render_caption.set(message);
                } else if let Some(prefix) = &queue_prefix {
                    self.render_caption.set(format!("{prefix} · Rendering…"));
                } else {
                    self.render_caption.set("Rendering…".to_owned());
                }
            }
            6 if !self.audio_export_cancelling.get() => {
                self.render_caption.set("Export paused".to_owned())
            }
            0 => {
                // The queue paths set these flags only after the core
                // synchronously publishes QUEUED, and no transition leads
                // back to IDLE, so a real export cannot be seen here. The
                // flags themselves are also the busy signal other paths
                // poll (see the close-guard autosave test, which simulates
                // a busy export flag-only), so do not clear them or fail
                // the export on sight of IDLE — just make it visible.
                log::warn!("audio export active flags set while the bounce renderer is idle");
            }
            _ => {}
        }
        if !self.audio_export_active.get() && !self.stem_export_active.get() {
            self.audio_export_cancelling.set(false);
            // A queue settle above (or a run armed by this poll's
            // dialog drain) advances to the next job right away; the
            // start itself only enqueues on the render worker.
            self.drive_export_queue(&core);
        }
    }

    /// Video frame poll (control rate, follows playhead): requests the
    /// frame for the playhead position and stashes it in `self.video_frame`
    /// when a new revision lands. The actual texture upload happens on the
    /// draw path, like the waveform.
    pub(in crate::ameui) fn poll_video(&mut self) {
        let Some(core) = self.core.clone() else {
            return;
        };
        if !self.show_video.get() {
            return;
        }
        let sample_rate = core.get_sample_rate().max(1.0);
        let seconds = core.get_playhead() as f64 / sample_rate;
        // Prefer the video-track clip covering the playhead (loads its
        // asset and requests clip-local time); fall back to the raw
        // single-asset request when no clip covers the position.
        let synced: serde_json::Value =
            serde_json::from_str(&core.sync_video_preview_json(seconds)).unwrap_or_default();
        if synced.get("ok") != Some(&serde_json::Value::Bool(true)) {
            let _ = core.request_video_frame(seconds);
        }
        let revision = core.get_video_frame_revision();
        // Poison-recovering read (round-11 B3): a poisoned lock used
        // to read as `last = 0` every poll, so the same revision was
        // reprocessed forever. The slot is a plain `u64` with no
        // invariant for a panic midway to break, and the `into_inner`
        // guard stays usable even though the poison flag itself
        // cannot be cleared on stable, so revision tracking keeps
        // working on a poisoned lock instead of spinning.
        let last = *self
            .video_revision
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if revision == 0 || revision == last {
            return;
        }
        let frame = core.get_video_frame();
        let (width, height) = if frame.len() >= 8 {
            (
                u32::from_le_bytes(frame[0..4].try_into().unwrap_or([0; 4])),
                u32::from_le_bytes(frame[4..8].try_into().unwrap_or([0; 4])),
            )
        } else {
            (0, 0)
        };
        let expected = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if width == 0
            || height == 0
            || width > 8192
            || height > 8192
            || frame.len() < 8
            || frame.len() != expected.saturating_add(8)
        {
            // Malformed frame (B3): deliberately drop it AND advance
            // the revision, so the same malformed revision is not
            // refetched every poll (previously returned without
            // advancing, spinning on `get_video_frame` forever).
            // Surfaced once via the poll-mirror dedupe, which reports
            // through the transport feedback; a later valid frame
            // clears the source so a recurrence surfaces again.
            *self
                .video_revision
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = revision;
            self.note_poll_mirror_error("video frame", "Video frame invalid".to_owned());
            return;
        }
        self.video_frame = Some(frame[8..].to_vec());
        self.video_size = Some((width, height));
        self.clear_poll_mirror_error("video frame");
        // Advance through the poison-recovering guard too: the old
        // `if let Ok` skipped the advance on a poisoned lock and
        // re-stashed the identical frame every tick.
        *self
            .video_revision
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = revision;
    }

    /// Moufu connector poll. Same event discipline as the dock's live
    /// link timer: publish the snapshot when it changes while an outbound
    /// link is registered, and mirror the queue effects into the card.
    /// Runs every 8th tick (~250ms) so the drain does not contend with the
    /// 30 Hz engine poll.
    pub(in crate::ameui) fn poll_moufu(&mut self) {
        let Some(publisher) = self.moufu_publisher.clone() else {
            return;
        };
        if self.tick % 8 != 0 {
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        if self.moufu_has_outbound.load(Ordering::Acquire) {
            let revision = core.project_layout_revision();
            let should_publish = self
                .moufu_last_revision
                .lock()
                .map(|last| *last != Some(revision))
                .unwrap_or(true);
            if should_publish {
                crate::ui_shared::moufu_layout::publish_project_snapshot(
                    &publisher,
                    &core,
                    core.audio_input_assignments()
                        .into_iter()
                        .map(|assignment| (assignment.track_id, assignment.channels))
                        .collect(),
                    true,
                );
                if let Ok(mut last) = self.moufu_last_revision.lock() {
                    *last = Some(revision);
                }
            }
        }
        for event in publisher.drain_events() {
            match event {
                MoufuEvent::ConnectionConfigured { enabled } => {
                    self.moufu_outbound_link_ids
                        .lock()
                        .map(|mut set| set.clear())
                        .unwrap_or(());
                    self.moufu_has_outbound.store(false, Ordering::Release);
                    self.moufu_last_revision
                        .lock()
                        .map(|mut rev| *rev = None)
                        .unwrap_or(());
                    self.moufu_remote_versions
                        .lock()
                        .map(|mut remote| remote.clear())
                        .unwrap_or(());
                    self.moufu_entity_labels.set(Vec::new());
                    self.moufu_entity_ids.set(Vec::new());
                    self.moufu_link_labels.set(Vec::new());
                    self.moufu_link_ids.set(Vec::new());
                    self.moufu_entity_selected.set(0);
                    self.moufu_link_selected.set(0);
                    self.moufu_remote_source.set(String::new());
                    self.moufu_preview
                        .set("No linked project state received.".to_owned());
                    self.moufu_status.set(if enabled {
                        "MOUFU CONNECTING".to_owned()
                    } else {
                        "MOUFU NOT CONFIGURED".to_owned()
                    });
                }
                MoufuEvent::Connected { server_version } => {
                    log::info!("Connected to Moufu server {server_version}");
                    self.moufu_status.set("MOUFU CONNECTED".to_owned());
                    let _ = publisher.list_entities();
                    let _ = publisher.list_links();
                }
                MoufuEvent::Disconnected { reason } => {
                    log::debug!("Moufu reconnect scheduled: {reason}");
                    self.moufu_outbound_link_ids
                        .lock()
                        .map(|mut set| set.clear())
                        .unwrap_or(());
                    self.moufu_has_outbound.store(false, Ordering::Release);
                    self.moufu_last_revision
                        .lock()
                        .map(|mut rev| *rev = None)
                        .unwrap_or(());
                    self.moufu_status.set("MOUFU RECONNECTING".to_owned());
                    self.status
                        .set(format!("MOUFU INTERRUPTED; RETRYING: {reason}"));
                }
                MoufuEvent::EntityList(entities) => {
                    let project_entities: Vec<_> = entities
                        .iter()
                        .filter(|entity| {
                            entity.data_type == HIRARI_PROJECT_DATA_TYPE
                                && entity.id.0 != HIRARI_PROJECT_ENTITY
                        })
                        .collect();
                    let labels: Vec<String> = project_entities
                        .iter()
                        .map(|entity| {
                            format!("{} · {} · {}", entity.source_app, entity.name, entity.id.0)
                        })
                        .collect();
                    let ids: Vec<String> = project_entities
                        .iter()
                        .map(|entity| entity.id.0.clone())
                        .collect();
                    let count = labels.len();
                    if !labels.is_empty() {
                        self.moufu_entity_selected.set(0);
                    }
                    self.moufu_entity_labels.set(labels);
                    self.moufu_entity_ids.set(ids);
                    self.moufu_status
                        .set(format!("MOUFU CONNECTED · {count} PROJECT ENTITIES"));
                }
                MoufuEvent::LinkList(links) => {
                    let outbound: HashSet<String> = links
                        .iter()
                        .filter(|link| {
                            link.source_entity.0 == HIRARI_PROJECT_ENTITY
                                && link.target_entity.0 != HIRARI_PROJECT_ENTITY
                                && link.status == LinkStatus::Active
                        })
                        .map(|link| link.link_id.to_string())
                        .collect();
                    let had_new = outbound.iter().any(|id| {
                        self.moufu_outbound_link_ids
                            .lock()
                            .map(|set| !set.contains(id))
                            .unwrap_or(true)
                    });
                    if had_new {
                        // A freshly linked peer needs the current snapshot
                        // even when the project has not moved. Only advance
                        // the revision once the republish actually lands,
                        // so a failed publish is retried next tick.
                        if publisher.republish_latest_layout() {
                            if let Ok(mut rev) = self.moufu_last_revision.lock() {
                                *rev = Some(core.project_layout_revision());
                            }
                        }
                    }
                    if outbound.is_empty() {
                        self.moufu_last_revision
                            .lock()
                            .map(|mut rev| *rev = None)
                            .unwrap_or(());
                    }
                    if let Ok(mut set) = self.moufu_outbound_link_ids.lock() {
                        *set = outbound.clone();
                    }
                    self.moufu_has_outbound
                        .store(!outbound.is_empty(), Ordering::Release);
                    let relevant: Vec<_> = links
                        .iter()
                        .filter(|link| {
                            link.source_entity.0 == HIRARI_PROJECT_ENTITY
                                || link.target_entity.0 == HIRARI_PROJECT_ENTITY
                        })
                        .collect();
                    let labels: Vec<String> = relevant
                        .iter()
                        .map(|link| {
                            format!(
                                "{} → {} · {:?}",
                                link.source_entity.0, link.target_entity.0, link.status
                            )
                        })
                        .collect();
                    let ids: Vec<String> = relevant
                        .iter()
                        .map(|link| link.link_id.to_string())
                        .collect();
                    let count = labels.len();
                    if !labels.is_empty() {
                        self.moufu_link_selected.set(0);
                    }
                    // Forget snapshots for sources whose links went away.
                    let inbound_sources: HashSet<&str> = links
                        .iter()
                        .filter(|link| {
                            link.target_entity.0 == HIRARI_PROJECT_ENTITY
                                && link.status == LinkStatus::Active
                        })
                        .map(|link| link.source_entity.0.as_str())
                        .collect();
                    if let Ok(mut versions) = self.moufu_remote_versions.lock() {
                        versions.retain(|source, _| inbound_sources.contains(source.as_str()));
                    }
                    let remote_source = self.moufu_remote_source.get();
                    if !remote_source.is_empty()
                        && !inbound_sources.contains(remote_source.as_str())
                    {
                        self.moufu_remote_source.set(String::new());
                        self.moufu_preview
                            .set("No active inbound project link.".to_owned());
                    }
                    self.moufu_link_labels.set(labels);
                    self.moufu_link_ids.set(ids);
                    self.moufu_status
                        .set(format!("MOUFU CONNECTED · {count} PROJECT LINKS"));
                }
                MoufuEvent::EntityUpdated(change) => {
                    let accepted = self
                        .moufu_remote_versions
                        .lock()
                        .map(|mut versions| {
                            accept_moufu_version(
                                &mut versions,
                                &change.entity_id.0,
                                change.version,
                                change.is_transient,
                            )
                        })
                        .unwrap_or(false);
                    if accepted {
                        let (source, preview) = linked_project_preview(
                            &change.entity_id.0,
                            change.version,
                            change.is_transient,
                            &change.payload,
                        );
                        self.moufu_remote_source.set(source);
                        self.moufu_preview.set(preview);
                    }
                }
                MoufuEvent::EntityState {
                    entity_id,
                    version,
                    payload,
                } => {
                    let accepted = self
                        .moufu_remote_versions
                        .lock()
                        .map(|mut versions| {
                            accept_moufu_version(&mut versions, &entity_id.0, version, false)
                        })
                        .unwrap_or(false);
                    if accepted {
                        let (source, preview) =
                            linked_project_preview(&entity_id.0, version, false, &payload);
                        self.moufu_remote_source.set(source);
                        self.moufu_preview.set(preview);
                    }
                }
                _ => {}
            }
        }
    }
}

fn range_label(kind: AudioExportKind) -> &'static str {
    match kind {
        AudioExportKind::Mix => "Mix",
        AudioExportKind::Cycle => "Cycle",
        AudioExportKind::Stems => "Stem",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn destination() -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder =
            std::env::temp_dir().join(format!("hirari-export-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        folder
    }

    fn invoke(app: &mut HirariAmeApp, action_id: &str) {
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        });
    }

    fn wait_for_dialog(app: &HirariAmeApp, core: &HirariCore) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.audio_export_request.borrow().is_some() && Instant::now() < deadline {
            app.poll_audio_export_dialog(core);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            app.audio_export_request.borrow().is_none(),
            "picker callback timed out"
        );
    }

    fn wait_for_render(app: &mut HirariAmeApp) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.audio_export_busy() && Instant::now() < deadline {
            app.poll_render();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            !app.audio_export_busy(),
            "export did not reach a terminal state"
        );
    }

    #[test]
    fn pause_and_resume_buttons_drive_the_bounce() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        // A long cycle range keeps the offline bounce in flight long
        // enough to pause it deterministically.
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(64.0);
        app.export_format.set(0);
        app.export_tail_index.set(0);
        let dir = destination();
        let path = dir.join("long cycle.wav");

        ame_ui::platform::test_hooks::set_next_save_dialog(dir.join("long cycle"));
        invoke(&mut app, "export.bounce_selection");
        wait_for_dialog(&app, &core);
        assert!(app.audio_export_active.get());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !core.pause_render() {
            assert!(Instant::now() < deadline, "export never became pausable");
            std::thread::sleep(Duration::from_millis(2));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.poll_render();
            if app.render_caption.get() == "Export paused" {
                break;
            }
            assert!(Instant::now() < deadline, "export did not pause");
            std::thread::sleep(Duration::from_millis(2));
        }

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let pause = harness
            .find_button("Pause export")
            .expect("pause button must paint");
        assert!(
            !harness.click_button(pause).unwrap(),
            "pause must be disabled while already paused"
        );
        if let Ok(output) = std::env::var("HIRARI_PAUSE_SHOT") {
            harness
                .render_frame_png(std::path::Path::new(&output))
                .unwrap();
        }
        let resume = harness
            .find_button("Resume export")
            .expect("resume button must paint");
        assert!(harness.click_button(resume).unwrap(), "resume must engage");

        let deadline = Instant::now() + Duration::from_secs(30);
        while harness.app().audio_export_busy() {
            harness.app_mut().poll_render();
            assert!(
                Instant::now() < deadline,
                "export did not finish after resume"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(harness.app().render_caption.get(), "Audio exported");
        let wav = std::fs::read(&path).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn auto_separate_bounce_writes_stems_when_enabled_and_stays_idle_when_off() {
        // Batch 557: the opt-in auto-split helper writes the
        // four plane files beside a finished WAV bounce only
        // when enabled, and captions the outcome.
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let dir = destination();
        let path = dir.join("bounce.wav");
        let frames = 8192usize;
        let mut samples = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let t = i as f64;
            let center = 0.5 * (2.0 * std::f64::consts::PI * 32.0 * t / 2048.0).sin();
            let side = 0.5 * (2.0 * std::f64::consts::PI * 96.0 * t / 2048.0).sin();
            samples[2 * i] = (center + side) as f32;
            samples[2 * i + 1] = (center - side) as f32;
        }
        hirari_core_bridge::export::write_wav_pcm16(&path, &samples, 48_000, 2).unwrap();
        app.render_caption.set("Audio exported".to_owned());

        app.maybe_auto_separate_bounce(&core, &path);
        assert!(
            !dir.join("bounce_vocals.wav").exists(),
            "disabled auto-split must not write stems"
        );
        assert_eq!(app.render_caption.get(), "Audio exported");

        // Batch 558: while a loudness settle is still pending
        // (caption "Normalizing loudness…") the synchronous
        // entry point stays idle — the async harvest splits
        // after the outcome lands instead.
        app.export_auto_separate.set(true);
        app.render_caption.set("Normalizing loudness…".to_owned());
        app.maybe_auto_separate_bounce(&core, &path);
        assert!(
            !dir.join("bounce_vocals.wav").exists(),
            "pending loudness settle must not split yet"
        );
        app.render_caption.set("Audio exported".to_owned());
        app.maybe_auto_separate_bounce(&core, &path);
        for name in ["vocals", "drums", "bass", "other"] {
            assert!(
                dir.join(format!("bounce_{name}.wav")).exists(),
                "{name} stem file must exist beside the bounce"
            );
        }
        assert!(
            app.render_caption
                .get()
                .contains("stems separated beside it"),
            "caption must report the split: {}",
            app.render_caption.get()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cycle_export_keeps_the_selected_path_format_and_frame_range() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        app.cycle_start_beats.set(1.0);
        app.cycle_end_beats.set(1.5);
        app.export_format.set(3);
        app.export_tail_index.set(5);
        let dir = destination();
        let path = dir.join("chosen cycle.wav");

        ame_ui::platform::test_hooks::set_next_save_dialog(dir.join("chosen cycle"));
        invoke(&mut app, "export.bounce_selection");
        // The picker must retain the initial settings even if state changes
        // before its result is delivered back to the UI.
        app.export_format.set(0);
        app.cycle_end_beats.set(6.0);
        wait_for_dialog(&app, &core);
        assert!(app.audio_export_active.get());
        wait_for_render(&mut app);
        assert_eq!(app.render_caption.get(), "Audio exported");
        assert_eq!(app.audio_export_destination.get(), Some(path.clone()));
        let wav = std::fs::read(&path).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        let fmt_chunk = wav.windows(4).position(|window| window == b"fmt ").unwrap();
        assert_eq!(
            u16::from_le_bytes(wav[fmt_chunk + 22..fmt_chunk + 24].try_into().unwrap()),
            24
        );
        let chunk = wav.windows(4).position(|window| window == b"data").unwrap();
        let data_len = u32::from_le_bytes(wav[chunk + 4..chunk + 8].try_into().unwrap());
        let frames = core.beats_to_samples(1.5) - core.beats_to_samples(1.0);
        assert_eq!(u64::from(data_len), frames * 2 * 3);

        ame_ui::platform::test_hooks::set_next_save_dialog(&path);
        invoke(&mut app, "spotlight.render master");
        wait_for_dialog(&app, &core);
        assert!(app.render_caption.get().contains("already exists"));
        assert_eq!(std::fs::read(&path).unwrap(), wav);
        app.poll_render();
        assert!(app.render_caption.get().contains("already exists"));

        let mix = dir.join("separate mix.wav");
        app.export_format.set(2);
        app.export_tail_index.set(1);
        ame_ui::platform::test_hooks::set_next_save_dialog(&mix);
        invoke(&mut app, "export.render");
        wait_for_dialog(&app, &core);
        wait_for_render(&mut app);
        assert_eq!(app.render_caption.get(), "Audio exported");
        assert_eq!(app.audio_export_destination.get(), Some(mix.clone()));
        assert!(core.validate_render_output(mix.to_str().unwrap(), false));
        if let Ok(shot) = std::env::var("HIRARI_AUDIO_EXPORT_SHOT") {
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1240,
                    height: 806,
                },
            )
            .unwrap();
            harness.set_full_bleed(true).unwrap();
            harness
                .render_frame_png(std::path::Path::new(&shot))
                .unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn enqueue_queue_job(core: &HirariCore, name: &str) {
        let job = serde_json::json!({
            "name": name,
            "codec": "WAV",
            "bit_depth": 16,
            "sample_rate": 48000,
            "normalize": false,
            "lufs_target": -23.0,
        });
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job.to_string())).unwrap();
        assert_eq!(response["ok"], true, "enqueue {name}: {response}");
    }

    fn queue_snapshot_jobs(core: &HirariCore) -> Vec<String> {
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        snapshot["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|job| job["name"].as_str().unwrap().to_owned())
            .collect()
    }

    /// App whose project renders for a while (a long note), with the
    /// given queue jobs enqueued, ready for a RUN QUEUE pick of `dir`.
    fn queue_run_app(
        jobs: &[&str],
        beats: f64,
    ) -> (HirariAmeApp, std::rc::Rc<HirariCore>, PathBuf) {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(beats);
        core.set_midi_note(track, 60, 100, start, length);
        for job in jobs {
            enqueue_queue_job(&core, job);
        }
        let dir = destination();
        (app, core, dir)
    }

    #[test]
    fn export_queue_poll_starts_one_async_job_at_a_time() {
        let (mut app, core, dir) = queue_run_app(&["queue-a", "queue-b"], 16.0);
        push_dialog_outcome(
            &app.pending_export_queue,
            DialogOutcome::Picked(dir.clone()),
        );

        // The poll that consumes the pick only starts job 1 on the
        // render worker: it returns long before the multi-second
        // bounce could finish, nothing is removed or published yet.
        let started = Instant::now();
        app.poll_engine();
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(100),
            "starting a queue job blocked the poll for {elapsed:?}"
        );
        assert!(app.audio_export_active.get(), "job 1 must be started");
        assert!(
            app.render_caption.get().contains("job 1/2"),
            "caption: {}",
            app.render_caption.get()
        );
        assert_eq!(queue_snapshot_jobs(&core), ["queue-a", "queue-b"]);
        // The worker may already hold streaming temp files in the
        // folder, but no published job file exists yet — the sync
        // executor would have written both within this poll.
        assert!(
            !dir.join("queue-a.wav").exists() && !dir.join("queue-b.wav").exists(),
            "no job may be rendered synchronously by the starting poll"
        );

        // Later polls advance the queue one settle at a time. Like
        // the other bounce tests, advancement runs through
        // `poll_render` (the settle + drive path); a full
        // `poll_engine` is exercised again once the bounce is idle.
        let mut saw_job_two = false;
        let deadline = Instant::now() + Duration::from_secs(30);
        while !app.render_caption.get().contains("Export queue finished") {
            app.poll_render();
            saw_job_two |= app.render_caption.get().contains("job 2/2");
            assert!(
                Instant::now() < deadline,
                "queue never finished; caption: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        for _ in 0..3 {
            app.poll_engine();
        }
        assert!(saw_job_two, "caption never showed job 2 of 2");
        assert!(
            app.transport_feedback
                .get()
                .unwrap_or_default()
                .contains("Export queue finished: 2"),
            "feedback: {:?}",
            app.transport_feedback.get()
        );
        assert!(queue_snapshot_jobs(&core).is_empty());
        for name in ["queue-a.wav", "queue-b.wav"] {
            let wav = std::fs::read(dir.join(name)).unwrap();
            assert_eq!(&wav[..4], b"RIFF", "{name} must be a WAV render");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_cancel_drops_in_flight_job_and_keeps_remaining() {
        let (mut app, core, dir) = queue_run_app(&["queue-a", "queue-b"], 16.0);
        push_dialog_outcome(
            &app.pending_export_queue,
            DialogOutcome::Picked(dir.clone()),
        );
        app.poll_engine();
        assert!(app.audio_export_active.get(), "job 1 must be started");
        assert!(app.render_caption.get().contains("job 1/2"));

        // Cancel through the export.cancel action while job 1 renders;
        // settle advancement uses `poll_render` like the other bounce
        // tests, then idle full polls prove the run does not restart.
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.render_caption.get() != "Export cancelled" {
            if !app.audio_export_cancelling.get() {
                invoke(&mut app, "export.cancel");
            }
            app.poll_render();
            assert!(
                Instant::now() < deadline,
                "cancel never settled; caption: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!app.audio_export_busy());

        // The cancelled job is dropped; the remaining job stays queued
        // and is never started by later polls.
        assert_eq!(queue_snapshot_jobs(&core), ["queue-b"]);
        for _ in 0..5 {
            app.poll_engine();
        }
        assert_eq!(queue_snapshot_jobs(&core), ["queue-b"]);
        assert!(
            !dir.join("queue-b.wav").exists(),
            "cancelled run must not render the next job"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cancelling_between_stems_rolls_back_the_already_published_stem() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        assert_ne!(core.add_audio_track(), 0);
        assert_ne!(core.add_audio_track(), 0);
        let dir = destination();
        app.export_tail_index.set(0);
        ame_ui::platform::test_hooks::set_next_folder_dialog(&dir);
        invoke(&mut app, "export.stems");
        wait_for_dialog(&app, &core);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !core
            .get_bounce_status()
            .is_some_and(|(state, _)| state == 3)
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(core.get_bounce_status().unwrap().0, 3);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        invoke(&mut app, "export.cancel");
        wait_for_render(&mut app);
        assert_eq!(app.render_caption.get(), "Export cancelled");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stem_encode_destination_swaps_extension_and_suffixes_collisions() {
        let wav = PathBuf::from("/tmp/hirari-stems/Kick.wav");
        // Free destination: straight extension swap (AAC publishes .m4a).
        assert_eq!(
            stem_encode_destination_with(&wav, "flac", |_| false),
            PathBuf::from("/tmp/hirari-stems/Kick.flac")
        );
        assert_eq!(
            stem_encode_destination_with(&wav, single_export_codec(7).unwrap().1, |_| false),
            PathBuf::from("/tmp/hirari-stems/Kick.m4a")
        );
        // Taken paths suffix _2, _3, … like the queue's naming.
        let taken = vec![
            PathBuf::from("/tmp/hirari-stems/Kick.flac"),
            PathBuf::from("/tmp/hirari-stems/Kick_2.flac"),
        ];
        assert_eq!(
            stem_encode_destination_with(&wav, "flac", |path| taken.contains(&path.to_path_buf())),
            PathBuf::from("/tmp/hirari-stems/Kick_3.flac")
        );
        // The filesystem wrapper suffixes a real pre-existing file.
        let dir = destination();
        std::fs::write(dir.join("Snare.flac"), b"already here").unwrap();
        assert_eq!(
            stem_encode_destination(&dir.join("Snare.wav"), "flac"),
            dir.join("Snare_2.flac")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ffmpeg_gate_failure_detail_reuses_the_core_gate_document() {
        assert_eq!(ffmpeg_gate_failure_detail(r#"{"ok":true}"#), None);
        assert_eq!(
            ffmpeg_gate_failure_detail(
                r#"{"ok":false,"code":"ffmpeg_unavailable","error":"ffmpeg is required to encode FLAC"}"#
            ),
            Some("ffmpeg is required to encode FLAC".to_owned())
        );
        assert_eq!(
            ffmpeg_gate_failure_detail(r#"{"ok":false,"code":"ffmpeg_unavailable"}"#),
            Some("ffmpeg_unavailable".to_owned())
        );
        // A malformed document never passes the gate silently.
        let detail = ffmpeg_gate_failure_detail("not json").expect("malformed gate must fail");
        assert!(detail.contains("ffmpeg"), "detail: {detail}");
    }

    #[test]
    fn stem_encode_captions_name_the_stem() {
        assert_eq!(
            stem_encode_progress_caption(1, 2, &PathBuf::from("Kick.wav")),
            "Encoding stem 1/2 · Kick"
        );
        assert_eq!(
            stem_encode_failure_caption(&PathBuf::from("Kick.wav"), "ffmpeg broke"),
            "Stem encode failed for Kick: ffmpeg broke"
        );
    }

    #[test]
    fn stem_encode_run_seeds_pending_and_clears_by_core() {
        let ptr = usize::MAX - 7;
        arm_stem_encode_run(ptr, "FLAC", "flac", 0);
        assert!(!stem_encode_pending_for(ptr));
        assert!(seed_stem_encode_run(
            ptr,
            vec![PathBuf::from("a.wav"), PathBuf::from("b.wav")]
        ));
        assert!(stem_encode_pending_for(ptr));
        // A different core neither seeds nor clears this run.
        assert!(!stem_encode_pending_for(ptr + 1));
        assert!(!seed_stem_encode_run(ptr + 1, vec![PathBuf::from("c.wav")]));
        clear_stem_encode_run(ptr + 1);
        assert!(stem_encode_pending_for(ptr));
        clear_stem_encode_run(ptr);
        assert!(!stem_encode_pending_for(ptr));
        assert!(!seed_stem_encode_run(ptr, vec![PathBuf::from("a.wav")]));
    }

    #[test]
    fn flac_stems_encode_at_settle_and_consume_wavs() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        assert_ne!(core.add_audio_track(), 0);
        assert_ne!(core.add_audio_track(), 0);
        app.export_format.set(4);
        app.export_tail_index.set(0);
        let dir = destination();

        // Without ffmpeg the gate must fail before any batch starts,
        // naming ffmpeg and writing nothing (core gate parity).
        let gate: serde_json::Value =
            serde_json::from_str(&core.export_ffmpeg_gate_json("FLAC")).unwrap();
        if gate["ok"].as_bool() != Some(true) {
            ame_ui::platform::test_hooks::set_next_folder_dialog(&dir);
            invoke(&mut app, "export.stems");
            wait_for_dialog(&app, &core);
            assert!(
                app.render_caption.get().contains("ffmpeg"),
                "caption: {}",
                app.render_caption.get()
            );
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
            std::fs::remove_dir_all(dir).unwrap();
            return;
        }

        ame_ui::platform::test_hooks::set_next_folder_dialog(&dir);
        invoke(&mut app, "export.stems");
        wait_for_dialog(&app, &core);
        let deadline = Instant::now() + Duration::from_secs(30);
        while app.audio_export_busy() {
            app.poll_render();
            assert!(
                Instant::now() < deadline,
                "stem encode never finished; caption: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(2));
        }

        let mut flacs = Vec::new();
        let mut wavs = 0usize;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            match path.extension().and_then(|ext| ext.to_str()) {
                Some("flac") => flacs.push(path),
                Some("wav") => wavs += 1,
                other => panic!("unexpected stem output {path:?}: {other:?}"),
            }
        }
        assert!(flacs.len() >= 2, "added tracks must stem out: {flacs:?}");
        assert_eq!(wavs, 0, "encode must consume every stem WAV: {flacs:?}");
        for flac in &flacs {
            assert_eq!(
                &std::fs::read(flac).unwrap()[..4],
                b"fLaC",
                "{} must be a FLAC file",
                flac.display()
            );
        }
        let expected = format!("Exported {} stems", flacs.len());
        assert_eq!(app.render_caption.get(), expected);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some(expected.as_str())
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Hand-decoded PCM16 WAV (fmt + data chunks) for loudness
    /// remeasurement of a published bounce.
    fn decode_pcm16_wav(path: &std::path::Path) -> (Vec<f32>, u16, u32) {
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(&bytes[..4], b"RIFF", "{path:?} must be a WAV render");
        let fmt = bytes.windows(4).position(|w| w == b"fmt ").unwrap();
        let channels = u16::from_le_bytes(bytes[fmt + 10..fmt + 12].try_into().unwrap());
        let rate = u32::from_le_bytes(bytes[fmt + 12..fmt + 16].try_into().unwrap());
        let data = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
        let samples = bytes[data..]
            .chunks_exact(2)
            .map(|chunk| f32::from(i16::from_le_bytes([chunk[0], chunk[1]])) / 32768.0)
            .collect::<Vec<_>>();
        (samples, channels, rate)
    }

    fn note_project(app: &HirariAmeApp, core: &HirariCore, beats: f64) -> u32 {
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(beats);
        core.set_midi_note(track, 60, 100, start, length);
        track
    }

    #[test]
    fn loudness_caption_reached_target_is_unchanged() {
        // Reached target: byte-identical to the caption before the
        // outcome existed.
        let outcome = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 5.0,
            achieved_lufs: Some(-14.0),
            ceiling_capped: false,
            peak_normalized_fallback: false,
            ceiling_dbtp: -1.0,
        };
        assert_eq!(
            loudness_normalized_caption(&outcome, -14.0),
            "Audio exported · normalized to -14 LUFS (+5.0 dB)"
        );
    }

    #[test]
    fn loudness_caption_ceiling_capped_is_honest() {
        // Ceiling-bound programme: the caption must name the achieved
        // loudness and must not claim the target was reached.
        let outcome = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 2.0,
            achieved_lufs: Some(-18.0),
            ceiling_capped: true,
            peak_normalized_fallback: false,
            ceiling_dbtp: -1.0,
        };
        let caption = loudness_normalized_caption(&outcome, -14.0);
        assert_eq!(
            caption,
            "Audio exported · normalized toward -14 LUFS — ceiling-capped at -18.0 LUFS (+2.0 dB)"
        );
        assert!(
            !caption.contains("normalized to -14 LUFS"),
            "caption: {caption}"
        );
    }

    #[test]
    fn loudness_caption_unmeasured_fallback_is_honest() {
        // Unmeasurable programme peak-normalized by the fallback:
        // the caption names the peak ceiling and carries no LUFS
        // claim at all.
        let outcome = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 25.0,
            achieved_lufs: None,
            ceiling_capped: false,
            peak_normalized_fallback: true,
            ceiling_dbtp: -1.0,
        };
        let caption = loudness_normalized_caption(&outcome, -14.0);
        assert_eq!(
            caption,
            "Audio exported · peak-normalized to -1 dBTP (loudness unmeasured)"
        );
        assert!(!caption.contains("LUFS"), "caption: {caption}");
    }

    #[test]
    fn queue_loudness_captions_reached_capped_and_fallback() {
        // Reached target: the job caption appends the same suffix
        // the single-WAV caption carries.
        let reached = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 3.5,
            achieved_lufs: Some(-23.0),
            ceiling_capped: false,
            peak_normalized_fallback: false,
            ceiling_dbtp: -1.0,
        };
        let suffix = loudness_outcome_suffix(&reached, -23.0);
        assert_eq!(suffix, "normalized to -23 LUFS (+3.5 dB)");
        assert_eq!(
            queue_job_completed_caption(1, 2, "queue-a", Some(&suffix)),
            "Exported queue job 1/2: queue-a · normalized to -23 LUFS (+3.5 dB)"
        );
        assert_eq!(
            queue_finished_caption(2, std::path::Path::new("/tmp/q"), Some(&suffix)),
            "Export queue finished: 2 file(s) in /tmp/q · normalized to -23 LUFS (+3.5 dB)"
        );

        // Ceiling-capped: names the achieved loudness, never claims
        // the target was reached.
        let capped = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 1.0,
            achieved_lufs: Some(-25.5),
            ceiling_capped: true,
            peak_normalized_fallback: false,
            ceiling_dbtp: -1.0,
        };
        let suffix = loudness_outcome_suffix(&capped, -23.0);
        assert_eq!(
            queue_job_completed_caption(2, 2, "queue-b", Some(&suffix)),
            "Exported queue job 2/2: queue-b · normalized toward -23 LUFS — ceiling-capped at -25.5 LUFS (+1.0 dB)"
        );

        // Unmeasured fallback: peak wording, no LUFS claim anywhere.
        let fallback = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 9.0,
            achieved_lufs: None,
            ceiling_capped: false,
            peak_normalized_fallback: true,
            ceiling_dbtp: -2.0,
        };
        let suffix = loudness_outcome_suffix(&fallback, -23.0);
        assert_eq!(suffix, "peak-normalized to -2 dBTP (loudness unmeasured)");
        let caption = queue_job_completed_caption(1, 1, "queue-c", Some(&suffix));
        assert!(!caption.contains("LUFS"), "caption: {caption}");
    }

    #[test]
    fn queue_captions_without_loudness_suffix_are_unchanged() {
        // Normalize off (no suffix): byte-identical to the captions
        // before queue loudness surfacing existed.
        assert_eq!(
            queue_job_completed_caption(1, 3, "plain", None),
            "Exported queue job 1/3: plain"
        );
        assert_eq!(
            queue_finished_caption(3, std::path::Path::new("/tmp/q"), None),
            "Export queue finished: 3 file(s) in /tmp/q"
        );
    }

    #[test]
    fn queue_wav_loudness_settle_decision_table() {
        use hirari_core_bridge::export::WavExportError;
        // Round-35 P2-3: only the true silence refusal deletes the
        // published file and fails the job.
        let silent = queue_wav_loudness_settle("queue-a", Err(WavExportError::SilentBuffer));
        assert_eq!(
            silent,
            QueueWavLoudnessSettle::Refused {
                message: "loudness normalize refused for queue-a: silent programme — no loudness to normalize"
                    .to_owned(),
            }
        );
        assert!(silent.removes_published_file() && silent.fails_job());

        // Decode-capacity refusal (the core decoder's sample-cap
        // message rides `Io`): keep the file, complete the job, and
        // caption the honest skipped suffix.
        let decode_cap = queue_wav_loudness_settle(
            "queue-a",
            Err(WavExportError::Io(
                "decoded audio exceeds the 512 MiB PCM limit".to_owned(),
            )),
        );
        assert_eq!(
            decode_cap,
            QueueWavLoudnessSettle::Skipped {
                suffix: "loudness normalize skipped: decoded audio exceeds the 512 MiB PCM limit"
                    .to_owned(),
            }
        );
        assert!(!decode_cap.removes_published_file() && !decode_cap.fails_job());
        let QueueWavLoudnessSettle::Skipped { suffix } = &decode_cap else {
            panic!("decode-cap must skip, not refuse: {decode_cap:?}");
        };
        assert_eq!(
            queue_job_completed_caption(1, 2, "queue-a", Some(suffix)),
            "Exported queue job 1/2: queue-a · loudness normalize skipped: decoded audio exceeds the 512 MiB PCM limit"
        );
        assert_eq!(
            queue_finished_caption(2, std::path::Path::new("/tmp/q"), Some(suffix)),
            "Export queue finished: 2 file(s) in /tmp/q · loudness normalize skipped: decoded audio exceeds the 512 MiB PCM limit"
        );

        // Plain IO and the remaining error classes keep the file too
        // (single-WAV parity): every non-silent variant skips.
        for (error, detail) in [
            (
                WavExportError::Io("disk went away".to_owned()),
                "disk went away",
            ),
            (WavExportError::FileTooLarge, "FileTooLarge"),
            (WavExportError::UnsupportedFormat, "UnsupportedFormat"),
            (WavExportError::InvalidSampleRate, "InvalidSampleRate"),
            (WavExportError::InvalidChannelCount, "InvalidChannelCount"),
            (WavExportError::EmptyBuffer, "EmptyBuffer"),
            (WavExportError::NonFiniteSample, "NonFiniteSample"),
            (WavExportError::IncompleteFrame, "IncompleteFrame"),
        ] {
            let decision = queue_wav_loudness_settle("queue-a", Err(error));
            assert_eq!(
                decision,
                QueueWavLoudnessSettle::Skipped {
                    suffix: format!("loudness normalize skipped: {detail}"),
                }
            );
            assert!(!decision.removes_published_file() && !decision.fails_job());
        }

        // Success keeps the normalized path untouched.
        let outcome = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 3.5,
            achieved_lufs: Some(-23.0),
            ceiling_capped: false,
            peak_normalized_fallback: false,
            ceiling_dbtp: -1.0,
        };
        let normalized = queue_wav_loudness_settle("queue-a", Ok(outcome));
        assert_eq!(normalized, QueueWavLoudnessSettle::Normalized(outcome));
        assert!(!normalized.removes_published_file() && !normalized.fails_job());
    }

    #[test]
    fn spawned_settle_normalizes_and_captions_like_the_sync_path() {
        // Batch 439: the worker-thread settle lands the same gain +
        // caption as the synchronous measured settle, and the
        // silent refusal crosses as (true, _) and removes the file.
        use hirari_core_bridge::export::{integrated_lufs_for_export, write_wav_pcm16};

        let dir = destination();
        let path = dir.join("spawn-settle.wav");
        let mut source = Vec::with_capacity(48_000 * 2);
        for frame in 0..48_000 {
            let sample =
                0.1 * (2.0 * std::f64::consts::PI * 1000.0 * frame as f64 / 48_000.0).sin() as f32;
            source.push(sample);
            source.push(sample);
        }
        write_wav_pcm16(&path, &source, 48_000, 2).unwrap();
        let before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        let target = before - 3.0;
        let receiver = spawn_single_wav_loudness_settle(path.clone(), target, -1.0);
        let result = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("settle worker must answer");
        let caption = single_wav_settle_caption(&result, &path, target);
        assert!(result.is_ok(), "settle must succeed: {caption}");
        assert!(
            caption.contains("normalized to") && caption.contains("LUFS"),
            "caption: {caption}"
        );
        assert!(path.exists(), "normalized file stays published");

        let silent_path = dir.join("spawn-settle-silent.wav");
        write_wav_pcm16(&silent_path, &vec![0.0; 4_800], 48_000, 1).unwrap();
        let receiver = spawn_single_wav_loudness_settle(silent_path.clone(), -14.0, -1.0);
        let result = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("silent settle worker must answer");
        assert!(
            matches!(&result, Err((true, _))),
            "silent programme must cross as a silent refusal: {result:?}"
        );
        let caption = single_wav_settle_caption(&result, &silent_path, -14.0);
        assert!(
            caption.contains("loudness normalize refused"),
            "caption: {caption}"
        );
        assert!(!silent_path.exists(), "silent refusal removes the file");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn spawned_queue_settle_normalizes_and_refuses_silence() {
        // Batch 440: the queue estimate-form settle thread lands
        // the same gain as the synchronous form, and silence
        // crosses as a silent refusal the poll-side decision maps
        // to Refused (file removal stays poll-side).
        use hirari_core_bridge::export::{integrated_lufs_for_export, write_wav_pcm16};

        let dir = destination();
        let path = dir.join("spawn-queue-settle.wav");
        let mut source = Vec::with_capacity(48_000 * 2);
        for frame in 0..48_000 {
            let sample =
                0.1 * (2.0 * std::f64::consts::PI * 1000.0 * frame as f64 / 48_000.0).sin() as f32;
            source.push(sample);
            source.push(sample);
        }
        write_wav_pcm16(&path, &source, 48_000, 2).unwrap();
        let before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        let target = before - 3.0;
        let receiver = spawn_queue_wav_loudness_settle(path.clone(), target, -1.0);
        let result = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("queue settle worker must answer");
        let outcome = result.expect("queue settle must succeed");
        let (samples, channels, rate) = decode_pcm16_wav(&path);
        let after = integrated_lufs_for_export(&samples, channels, rate).unwrap();
        assert!(
            (after - target).abs() < 0.5,
            "published file must land near target {target}: {after}"
        );
        assert!(!outcome.ceiling_capped);

        let silent_path = dir.join("spawn-queue-settle-silent.wav");
        write_wav_pcm16(&silent_path, &vec![0.0; 4_800], 48_000, 1).unwrap();
        let receiver = spawn_queue_wav_loudness_settle(silent_path.clone(), -14.0, -1.0);
        let result = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("silent queue settle worker must answer");
        assert!(
            matches!(&result, Err((true, _))),
            "silent programme must cross as a silent refusal: {result:?}"
        );
        assert!(
            silent_path.exists(),
            "removal is poll-side, not worker-side"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn loudness_caption_achieved_matches_remeasure_on_gate_straddle() {
        // Caption-level gate-straddle check (construction mirrors the
        // bridge test): the ≈−2.1 dB ceiling-bound turn-down pushes
        // quiet-tail blocks under the −70 LUFS gate, so the gated
        // result lands ~3 LU above the integrated+applied estimate.
        // The single-WAV caption must print the remeasured achieved
        // loudness (the measured settle wrapper's source), matching
        // an independent remeasure of the published file.
        use hirari_core_bridge::export::{integrated_lufs_for_export, write_wav_pcm16};

        let loud_amp = 0.080_f32;
        let medium_amp = loud_amp * 10f32.powf(-15.0 / 20.0);
        let quiet_amp = loud_amp * 10f32.powf(-48.0 / 20.0);
        let mut source = Vec::with_capacity(576_000 * 2);
        for (amplitude, frames) in [
            (loud_amp, 96_000usize),
            (medium_amp, 96_000),
            (quiet_amp, 384_000),
        ] {
            for frame in 0..frames {
                let sample = amplitude
                    * (2.0 * std::f64::consts::PI * 1000.0 * frame as f64 / 48_000.0).sin() as f32;
                source.push(sample);
                source.push(sample);
            }
        }
        for index in 0..8usize {
            let sample = if (index / 2) % 2 == 0 { 0.99 } else { -0.99 };
            source[(48_000 + index) * 2] = sample;
            source[(48_000 + index) * 2 + 1] = sample;
        }
        let integrated_before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        let target = integrated_before - 1.0;
        let dir = destination();
        let path = dir.join("gate-straddle.wav");
        write_wav_pcm16(&path, &source, 48_000, 2).unwrap();

        let outcome = normalize_published_wav_loudness_measured(&path, target, -1.0).unwrap();
        assert!(outcome.ceiling_capped, "outcome: {outcome:?}");
        let caption = loudness_normalized_caption(&outcome, target);
        let tail = caption
            .split("ceiling-capped at ")
            .nth(1)
            .unwrap_or_else(|| panic!("capped caption must name achieved: {caption}"));
        let reported: f32 = tail
            .split(" LUFS")
            .next()
            .unwrap()
            .parse()
            .unwrap_or_else(|_| panic!("caption achieved must parse: {caption}"));
        let (samples, channels, rate) = decode_pcm16_wav(&path);
        let remeasured = integrated_lufs_for_export(&samples, channels, rate).unwrap();
        assert!(
            (reported - remeasured).abs() < 0.15,
            "caption reports {reported} LUFS but published file remeasures \
             {remeasured} LUFS: {caption}"
        );
        let estimate = integrated_before + outcome.applied_db;
        assert!(
            (reported - estimate).abs() > 1.0,
            "gate straddle must drift the estimate: caption {reported} vs \
             estimate {estimate} (integrated_before {integrated_before}, \
             applied {})",
            outcome.applied_db
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn single_wav_export_normalizes_to_the_stored_preset() {
        use hirari_core_bridge::export::{integrated_lufs_for_export, true_peak_for_export};
        use hirari_core_bridge::loudness::LoudnessPreset;

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        note_project(&app, &core, 4.0);
        let gain_before = core.master_gain();
        let core_ptr = &*core as *const HirariCore as usize;
        crate::ameui::cards::set_queue_loudness_preset(core_ptr, Some(LoudnessPreset::Streaming));
        app.export_format.set(0);
        app.export_tail_index.set(0);
        let dir = destination();
        let path = dir.join("normalized mix.wav");

        ame_ui::platform::test_hooks::set_next_save_dialog(&path);
        invoke(&mut app, "export.render");
        wait_for_dialog(&app, &core);
        wait_for_render(&mut app);

        let caption = app.render_caption.get();
        assert!(path.exists(), "normalized bounce must be published");
        assert_eq!(
            core.master_gain(),
            gain_before,
            "normalize must never move the project master gain"
        );
        let (samples, channels, rate) = decode_pcm16_wav(&path);
        let true_peak_db =
            true_peak_for_export(&samples, channels, rate).expect("published bounce must measure");
        assert!(
            true_peak_db <= -0.99,
            "published true peak {true_peak_db} over the Streaming ceiling"
        );
        let integrated = integrated_lufs_for_export(&samples, channels, rate).unwrap();
        // Exact landing is proven at core level on synthetic
        // programme; here the rendered instrument's crest factor can
        // legitimately cap the gain below target.
        assert!(
            integrated <= -12.0 && integrated >= -30.0,
            "normalized bounce integrated {integrated} LUFS"
        );
        // The caption must claim only the achieved outcome
        // (round-30 P2-1): "normalized to -14 LUFS" only when this
        // bounce actually measures on target; a ceiling-capped
        // caption must name the measured loudness; the unmeasured
        // fallback names the peak ceiling and no LUFS at all. (This
        // test previously asserted the reached-target caption
        // unconditionally, which the capped case falsifies.)
        let reached = caption.contains("normalized to -14 LUFS");
        let capped = caption.contains("normalized toward -14 LUFS — ceiling-capped at ");
        let fallback = caption.contains("peak-normalized to -1 dBTP (loudness unmeasured)");
        assert!(
            reached || capped || fallback,
            "caption claims no honest loudness outcome: {caption}"
        );
        if reached {
            assert!(
                (integrated - (-14.0)).abs() <= 1.0,
                "caption claims -14 LUFS reached but bounce measures {integrated} LUFS: {caption}"
            );
        } else if capped {
            let tail = caption
                .split("ceiling-capped at ")
                .nth(1)
                .expect("capped caption must name the achieved loudness");
            let reported: f32 = tail
                .split(" LUFS")
                .next()
                .expect("capped caption must name the achieved loudness")
                .parse()
                .expect("capped caption achieved loudness must parse");
            assert!(
                (reported - integrated).abs() <= 1.0,
                "caption reports {reported} LUFS but bounce measures {integrated} LUFS: {caption}"
            );
        } else {
            assert!(
                !caption.contains("LUFS"),
                "fallback caption must not claim LUFS: {caption}"
            );
        }
        crate::ameui::cards::set_queue_loudness_preset(core_ptr, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn single_wav_export_loudness_normalize_refuses_silence() {
        use hirari_core_bridge::loudness::LoudnessPreset;

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        let core_ptr = &*core as *const HirariCore as usize;
        crate::ameui::cards::set_queue_loudness_preset(core_ptr, Some(LoudnessPreset::Streaming));
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(2.0);
        app.export_format.set(0);
        app.export_tail_index.set(0);
        let dir = destination();
        let path = dir.join("silent cycle.wav");

        ame_ui::platform::test_hooks::set_next_save_dialog(&path);
        invoke(&mut app, "export.bounce_selection");
        wait_for_dialog(&app, &core);
        wait_for_render(&mut app);

        let caption = app.render_caption.get();
        assert!(
            caption.contains("loudness normalize refused") && caption.contains("silent"),
            "caption: {caption}"
        );
        assert!(
            !path.exists(),
            "a refused normalize must not publish the unnormalized bounce as the export"
        );
        crate::ameui::cards::set_queue_loudness_preset(core_ptr, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn export_queue_wav_job_takes_loudness_gain_at_settle() {
        use hirari_core_bridge::export::{integrated_lufs_for_export, true_peak_for_export};

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        note_project(&app, &core, 8.0);
        let gain_before = core.master_gain();
        let job = serde_json::json!({
            "name": "queue-norm",
            "codec": "WAV",
            "bit_depth": 16,
            "sample_rate": 48000,
            "normalize": true,
            "lufs_target": -23.0,
        });
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job.to_string())).unwrap();
        assert_eq!(response["ok"], true, "enqueue: {response}");
        let dir = destination();
        push_dialog_outcome(
            &app.pending_export_queue,
            DialogOutcome::Picked(dir.clone()),
        );
        app.poll_engine();
        assert!(app.audio_export_active.get(), "job must be started");

        let deadline = Instant::now() + Duration::from_secs(30);
        while !app.render_caption.get().contains("Export queue finished") {
            app.poll_render();
            assert!(
                Instant::now() < deadline,
                "queue never finished; caption: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(queue_snapshot_jobs(&core).is_empty(), "job must be drained");
        let path = dir.join("queue-norm.wav");
        assert!(path.exists(), "normalized WAV job file must be published");
        assert_eq!(
            core.master_gain(),
            gain_before,
            "queue normalize must never move the project master gain"
        );
        let (samples, channels, rate) = decode_pcm16_wav(&path);
        let true_peak_db =
            true_peak_for_export(&samples, channels, rate).expect("job file must measure");
        assert!(
            true_peak_db <= -0.99,
            "job true peak {true_peak_db} over the EBU ceiling"
        );
        let integrated = integrated_lufs_for_export(&samples, channels, rate).unwrap();
        assert!(
            integrated <= -19.5 && integrated >= -32.0,
            "normalized job integrated {integrated} LUFS (target -23)"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Drives one enqueued job through a RUN QUEUE pick to its
    /// finished caption, returning the app/core/dir for assertions.
    fn run_queue_job_to_finish(app: &mut HirariAmeApp, core: &HirariCore, dir: &PathBuf) {
        push_dialog_outcome(
            &app.pending_export_queue,
            DialogOutcome::Picked(dir.clone()),
        );
        app.poll_engine();
        assert!(app.audio_export_active.get(), "job must be started");
        let deadline = Instant::now() + Duration::from_secs(30);
        while !app.render_caption.get().contains("Export queue finished") {
            app.poll_render();
            assert!(
                Instant::now() < deadline,
                "queue never finished; caption: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(queue_snapshot_jobs(core).is_empty(), "job must be drained");
    }

    #[test]
    fn export_queue_wav_job_completion_caption_reports_loudness_outcome() {
        use hirari_core_bridge::export::integrated_lufs_for_export;

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        note_project(&app, &core, 8.0);
        let job = serde_json::json!({
            "name": "queue-caption",
            "codec": "WAV",
            "bit_depth": 16,
            "sample_rate": 48000,
            "normalize": true,
            "lufs_target": -23.0,
        });
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job.to_string())).unwrap();
        assert_eq!(response["ok"], true, "enqueue: {response}");
        let dir = destination();
        run_queue_job_to_finish(&mut app, &core, &dir);

        let caption = app.render_caption.get();
        let path = dir.join("queue-caption.wav");
        assert!(path.exists(), "normalized WAV job file must be published");
        let (samples, channels, rate) = decode_pcm16_wav(&path);
        let integrated = integrated_lufs_for_export(&samples, channels, rate).unwrap();
        // The finished caption must carry the achieved outcome
        // (reached / ceiling-capped / unmeasured fallback), honestly
        // matching what the published job file measures.
        let reached = caption.contains("normalized to -23 LUFS");
        let capped = caption.contains("normalized toward -23 LUFS — ceiling-capped at ");
        let fallback = caption.contains("peak-normalized to -1 dBTP (loudness unmeasured)");
        assert!(
            caption.starts_with("Export queue finished: 1 file(s) in")
                && (reached || capped || fallback),
            "finished caption claims no honest loudness outcome: {caption}"
        );
        if reached {
            assert!(
                (integrated - (-23.0)).abs() <= 1.0,
                "caption claims -23 LUFS reached but job measures {integrated} LUFS: {caption}"
            );
        } else if capped {
            let tail = caption
                .split("ceiling-capped at ")
                .nth(1)
                .expect("capped caption must name the achieved loudness");
            let reported: f32 = tail
                .split(" LUFS")
                .next()
                .expect("capped caption must name the achieved loudness")
                .parse()
                .expect("capped caption achieved loudness must parse");
            assert!(
                (reported - integrated).abs() <= 1.0,
                "caption reports {reported} LUFS but job measures {integrated} LUFS: {caption}"
            );
        }
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some(caption.as_str()),
            "finished feedback must carry the same outcome caption"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn export_queue_encoder_job_completion_caption_reports_loudness_outcome() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        note_project(&app, &core, 8.0);
        // AIFF encodes natively (no ffmpeg gate), exercising the
        // encoder settle path: bounce to PCM16 scratch, core encodes
        // with the loudness gain, poll captions the recomputed
        // measure-only outcome.
        let job = serde_json::json!({
            "name": "queue-encoder",
            "codec": "AIFF",
            "bit_depth": 16,
            "sample_rate": 48000,
            "normalize": true,
            "lufs_target": -23.0,
        });
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job.to_string())).unwrap();
        assert_eq!(response["ok"], true, "enqueue: {response}");
        let dir = destination();
        run_queue_job_to_finish(&mut app, &core, &dir);

        let caption = app.render_caption.get();
        let reached = caption.contains("normalized to -23 LUFS");
        let capped = caption.contains("normalized toward -23 LUFS — ceiling-capped at ");
        let fallback = caption.contains("peak-normalized to -1 dBTP (loudness unmeasured)");
        assert!(
            caption.starts_with("Export queue finished: 1 file(s) in")
                && (reached || capped || fallback),
            "encoder finished caption claims no honest loudness outcome: {caption}"
        );
        let path = dir.join("queue-encoder.aiff");
        let aiff = std::fs::read(&path).expect("encoded AIFF job must be published");
        assert_eq!(&aiff[..4], b"FORM", "job file must be an AIFF encode");
        assert_eq!(&aiff[8..12], b"AIFF", "job file must be an AIFF encode");
        assert!(
            !dir.join(".hirari-queue-1-2.wav").exists(),
            "no queue scratch may remain beside the encoded job"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn choose_audio_export_reports_while_another_file_dialog_is_open() {
        // The Mix/Cycle/Stems buttons dispatch here from view.rs and
        // stay enabled while the save dialog is open (they disable
        // only on `audio_export_busy`, which excludes it): the
        // refusal must land on the render caption like the recording
        // and cycle-range refusals in the same function, and no
        // export dialog may launch behind the open one.
        for (kind, label) in [
            (AudioExportKind::Mix, "mix"),
            (AudioExportKind::Cycle, "cycle"),
            (AudioExportKind::Stems, "stems"),
        ] {
            let context = ame_ui::app::StateContext::default();
            let app = create_app(&context, None, None);
            app.save_dialog_open.set(true);
            app.render_caption.set(String::new());
            app.choose_audio_export(kind);
            assert_eq!(
                app.render_caption.get(),
                "Another file dialog is open",
                "{label} must report the dialog conflict"
            );
            assert!(
                app.audio_export_request.borrow().is_none(),
                "{label} must not arm an export behind the open dialog"
            );
            assert!(
                app.audio_export_dialog_result.borrow().is_empty(),
                "{label} must not launch a dialog behind the open one"
            );
        }
    }
}
