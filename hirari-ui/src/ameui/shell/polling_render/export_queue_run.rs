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
}include!("audio_export_busy.rs");
include!("settle_queue_after_loudness.rs");
include!("poll_moufu.rs");


fn range_label(kind: AudioExportKind) -> &'static str {
    match kind {
        AudioExportKind::Mix => "Mix",
        AudioExportKind::Cycle => "Cycle",
        AudioExportKind::Stems => "Stem",
    }
}

#[cfg(test)]
mod tests {
    include!("destination.rs");
    include!("queue_wav_loudness_settle_decision_table.rs");
}
