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
/// settle encode (core), which returns no outcome — the poll
/// recomputes it measure-only from the scratch (see
/// `queue_encoder_loudness_outcome`).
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

/// Interleaved-sample cap of the core decoders the queue settle
/// re-runs (`preview_audio_runtime_decode.rs`: both the Symphonia
/// loop and the WAV fallback refuse past 134,217,728 samples — total
/// interleaved samples, not frames). The encoder measure-only poll
/// recomputes an outcome core will only refuse past this cap, so it
/// must not read the scratch body at all for over-cap programmes
/// (round-35 P2-2): on the UI poll thread that was several GB of
/// allocation and minutes of stall for a caption-only recompute.
const QUEUE_MEASURE_MAX_SAMPLES: u64 = 134_217_728;

/// PCM16 RIFF header facts the measure-only reader needs before it
/// touches the data body: format plus claimed data-chunk location.
struct Pcm16WavHeader {
    channels: u16,
    sample_rate: u32,
    data_start: u64,
    data_size: u64,
}

/// Pure accept/reject over one parsed header against the real file
/// length: the claimed data chunk must fit inside the file (a
/// truncated chunk is refused, never clamped to a partial programme
/// — round-35 P3), must hold complete PCM16 frames, and must stay
/// within the core decoders' interleaved-sample cap measured above.
fn pcm16_wav_header_is_measurable(header: &Pcm16WavHeader, file_len: u64) -> bool {
    if header.channels == 0 {
        return false;
    }
    let frame_bytes = 2 * u64::from(header.channels);
    if header.data_size % frame_bytes != 0 {
        return false;
    }
    if header.data_size / 2 > QUEUE_MEASURE_MAX_SAMPLES {
        return false;
    }
    match header.data_start.checked_add(header.data_size) {
        Some(end) => end <= file_len,
        None => false,
    }
}

/// Header-only walk of a PCM16 scratch WAV: reads the RIFF/fmt
/// headers and seeks over every other chunk payload (never reading
/// bodies), returning the first post-fmt `data` chunk's location
/// only when [`pcm16_wav_header_is_measurable`] accepts it. Any
/// truncated chunk (claimed end past the file) refuses the header.
fn read_pcm16_wav_header(file: &mut std::fs::File, file_len: u64) -> Option<Pcm16WavHeader> {
    use std::io::{Read, Seek, SeekFrom};
    if file_len < 12 {
        return None;
    }
    let mut riff = [0u8; 12];
    file.seek(SeekFrom::Start(0)).ok()?;
    file.read_exact(&mut riff).ok()?;
    if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
        return None;
    }
    let mut format: Option<(u16, u32)> = None;
    let mut offset = 12u64;
    loop {
        if offset.checked_add(8)? > file_len {
            return None;
        }
        let mut chunk_header = [0u8; 8];
        file.seek(SeekFrom::Start(offset)).ok()?;
        file.read_exact(&mut chunk_header).ok()?;
        let id = &chunk_header[0..4];
        let size = u64::from(u32::from_le_bytes(chunk_header[4..8].try_into().ok()?));
        let chunk_start = offset.checked_add(8)?;
        let chunk_end = chunk_start.checked_add(size)?;
        // Truncated chunk (data included): refuse rather than
        // measuring the partial programme a clamped read would give.
        if chunk_end > file_len {
            return None;
        }
        match id {
            b"fmt " => {
                if size >= 16 {
                    let mut fmt = [0u8; 16];
                    file.seek(SeekFrom::Start(chunk_start)).ok()?;
                    file.read_exact(&mut fmt).ok()?;
                    let audio_format = u16::from_le_bytes([fmt[0], fmt[1]]);
                    let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
                    let sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
                    let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
                    if audio_format != 1 || bits != 16 || channels == 0 || sample_rate == 0 {
                        return None;
                    }
                    format = Some((channels, sample_rate));
                }
            }
            b"data" => {
                if let Some((channels, sample_rate)) = format {
                    let header = Pcm16WavHeader {
                        channels,
                        sample_rate,
                        data_start: chunk_start,
                        data_size: size,
                    };
                    // Over-cap / truncated / unaligned: caption no
                    // outcome and read no body (the core settle
                    // proceeds to its own honest refusal).
                    return pcm16_wav_header_is_measurable(&header, file_len).then_some(header);
                }
                // Data before fmt carries no samples (legacy reader
                // semantics); keep walking for a post-fmt data chunk.
            }
            _ => {}
        }
        // RIFF chunks are word-aligned: odd sizes carry one pad byte.
        // Seeking (not reading) skips payloads, however large.
        offset = chunk_end.checked_add(size % 2)?;
    }
}

/// Minimal PCM16 RIFF reader for the queue's encoder scratch WAVs
/// (the bridge bounce publishes PCM16 there). Anything else (float,
/// 24-bit, extensible fmt, truncated, over the core sample cap)
/// returns `None` so the caller captions no loudness outcome rather
/// than guessing one. The header walk seeks over chunk bodies and
/// the body is read only after the cap/truncation checks pass, so an
/// over-cap scratch costs a bounded header read, never its body.
fn decode_pcm16_wav_file(path: &std::path::Path) -> Option<(Vec<f32>, u16, u32)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    let header = read_pcm16_wav_header(&mut file, file_len)?;
    let data_size = usize::try_from(header.data_size).ok()?;
    let mut bytes = vec![0u8; data_size];
    file.seek(SeekFrom::Start(header.data_start)).ok()?;
    file.read_exact(&mut bytes).ok()?;
    let samples = bytes
        .chunks_exact(2)
        .map(|chunk| f32::from(i16::from_le_bytes([chunk[0], chunk[1]])) / 32768.0)
        .collect();
    Some((samples, header.channels, header.sample_rate))
}

/// The exact pending encoder scratch named by the core queue
/// snapshot (`pending_scratch_wav`, additive field): the file the
/// settle will encode. Preferred over the mtime scan below — under a
/// concurrent same-dir export or a stale touched scratch, mtime can
/// pick the wrong programme and the caption would lie about the
/// encoded file (round-35 P3). `None` when the snapshot is unreadable
/// or no encoder job is pending.
fn export_queue_pending_scratch(core: &HirariCore) -> Option<std::path::PathBuf> {
    let snapshot: serde_json::Value =
        serde_json::from_str(&core.export_queue_snapshot_json()).ok()?;
    let path = snapshot["pending_scratch_wav"].as_str()?;
    (!path.is_empty()).then(|| std::path::PathBuf::from(path))
}

/// The in-flight encoder queue job's scratch WAV in `output_dir`,
/// by latest modification: fallback for when the core snapshot does
/// not name one (older snapshot shape / unreadable). The bridge
/// names it `.hirari-queue-{nonce}.wav` beside the final path,
/// consumes it at settle, and at most one job is in flight, so the
/// candidate with the latest modification (the just-finished bounce)
/// is normally the in-flight job's scratch. Stale scratches from an
/// abandoned earlier run are older and never win while a bounce has
/// just completed. Pure directory seam for tests via the filesystem.
fn queue_encoder_scratch(output_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut newest: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
    for entry in std::fs::read_dir(output_dir).ok()? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(".hirari-queue-") || !name.ends_with(".wav") {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        if newest
            .as_ref()
            .is_none_or(|(current, _)| modified > *current)
        {
            newest = Some((modified, entry.path()));
        }
    }
    newest.map(|(_, path)| path)
}

/// Measure-only loudness outcome for an encoder queue job about to
/// settle: decode its PCM16 scratch (header-capped before any body
/// read — see [`decode_pcm16_wav_file`]) and run the core's
/// measure-only outcome computation (same samples, bit depth,
/// target, derived ceiling and flags as the outcome-returning
/// prepare the core settle encode runs, but no gained copy is
/// materialized for a caption-only recompute) — the gain lands
/// exactly once, inside the core encode. `None` (no scratch,
/// unreadable/over-cap/truncated scratch, refused normalization)
/// captions no outcome; a refusal still fails the encode in core
/// exactly as before.
fn queue_encoder_loudness_outcome(
    exact_scratch: Option<&std::path::Path>,
    output_dir: &std::path::Path,
    target_lufs: f32,
    bit_depth: u32,
) -> Option<hirari_core_bridge::export::LoudnessNormalizeOutcome> {
    // Exact pending scratch from the core snapshot wins outright:
    // when the core names one, measure only that file (even if it now
    // reads as missing/refused → None, never a guessed neighbour).
    // The mtime scan is only the no-name fallback.
    let scratch = match exact_scratch {
        Some(path) => path.to_path_buf(),
        None => queue_encoder_scratch(output_dir)?,
    };
    let (samples, channels, sample_rate) = decode_pcm16_wav_file(&scratch)?;
    hirari_core_bridge::export::measure_loudness_normalized_export_outcome(
        &samples,
        bit_depth,
        sample_rate,
        channels,
        target_lufs,
    )
    .ok()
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
}

impl HirariAmeApp {
    pub(in crate::ameui) fn audio_export_busy(&self) -> bool {
        self.project_load_request.get().is_some()
            || self.backup_restore_request.get().is_some()
            || self.freeze_track_name.get().is_some()
            || self.audio_export_request.borrow().is_some()
            || self.render_in_place.borrow().is_some()
            || self.audio_export_active.get()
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
        if self.project_load_request.get().is_some()
            || self.audio_export_busy()
            || self.save_dialog_open.get()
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

    pub(in crate::ameui) fn poll_render(&mut self) {
        self.poll_render_in_place_import();
        let stems = self.stem_export_active.get();
        if !stems && !self.audio_export_active.get() {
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
                // jobs normalize inside their settle encode (core);
                // the core returns no outcome there, so the poll
                // recomputes it measure-only from the encoder scratch
                // before the settle consumes it. Either way a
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
                if !self.audio_export_cancelling.get() {
                    if let Some((name, Some(destination))) = export_queue_current_run(core_ptr) {
                        if let Some(job) = export_queue_job_loudness(&core, &name) {
                            let target = job.target_lufs;
                            if job.codec == "WAV" {
                                let ceiling =
                                    hirari_core_bridge::export::loudness_ceiling_for_target(target);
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
                            } else if let Some(output_dir) = destination.parent() {
                                let pending_scratch = export_queue_pending_scratch(&core);
                                queue_loudness = queue_encoder_loudness_outcome(
                                    pending_scratch.as_deref(),
                                    output_dir,
                                    target,
                                    job.bit_depth,
                                )
                                .map(|outcome| (outcome, target));
                            }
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
                            match normalize_published_wav_loudness_measured(
                                &destination,
                                target,
                                ceiling,
                            ) {
                                Ok(outcome) => loudness_normalized_caption(&outcome, target),
                                Err(hirari_core_bridge::export::WavExportError::SilentBuffer) => {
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
                        _ => "Audio exported".to_owned(),
                    };
                    self.render_caption.set(caption);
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
    fn pcm16_scratch_reader_parses_chunks_and_rejects_other_depths() {
        fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut out = id.to_vec();
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(payload);
            if payload.len() % 2 == 1 {
                out.push(0);
            }
            out
        }
        fn fmt_chunk(bits: u16) -> Vec<u8> {
            let mut fmt = Vec::new();
            fmt.extend_from_slice(&1u16.to_le_bytes());
            fmt.extend_from_slice(&2u16.to_le_bytes());
            fmt.extend_from_slice(&48_000u32.to_le_bytes());
            fmt.extend_from_slice(&192_000u32.to_le_bytes());
            fmt.extend_from_slice(&4u16.to_le_bytes());
            fmt.extend_from_slice(&bits.to_le_bytes());
            chunk(b"fmt ", &fmt)
        }
        let mut data = Vec::new();
        for sample in [0i16, 16_384, -16_384, 32_767] {
            data.extend_from_slice(&sample.to_le_bytes());
        }
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&0u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        // Odd-sized unknown chunk before data exercises pad handling.
        wav.extend_from_slice(&chunk(b"JUNK", &[7, 7, 7]));
        wav.extend_from_slice(&fmt_chunk(16));
        wav.extend_from_slice(&chunk(b"data", &data));

        let dir = destination();
        let path = dir.join("scratch.wav");
        std::fs::write(&path, &wav).unwrap();
        let (samples, channels, rate) = decode_pcm16_wav_file(&path).expect("PCM16 scratch parses");
        assert_eq!((channels, rate), (2, 48_000));
        assert_eq!(samples, vec![0.0, 0.5, -0.5, 32_767.0 / 32_768.0]);

        let mut wav24 = b"RIFF".to_vec();
        wav24.extend_from_slice(&0u32.to_le_bytes());
        wav24.extend_from_slice(b"WAVE");
        wav24.extend_from_slice(&fmt_chunk(24));
        wav24.extend_from_slice(&chunk(b"data", &data));
        std::fs::write(&path, wav24).unwrap();
        assert!(
            decode_pcm16_wav_file(&path).is_none(),
            "non-PCM16 scratch must caption no outcome"
        );
        std::fs::remove_dir_all(dir).unwrap();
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
    fn pcm16_header_measurable_checks_cap_truncation_and_alignment() {
        // Pure header decision (round-35 P2-2/P3): the cap is the
        // core decoders' interleaved-sample limit, so a stereo
        // programme at exactly the cap is measurable and one frame
        // past it is not — decided from the header alone.
        fn header(data_size: u64) -> Pcm16WavHeader {
            Pcm16WavHeader {
                channels: 2,
                sample_rate: 48_000,
                data_start: 44,
                data_size,
            }
        }
        assert!(pcm16_wav_header_is_measurable(&header(8), 52));
        let at_cap = QUEUE_MEASURE_MAX_SAMPLES * 2;
        assert!(pcm16_wav_header_is_measurable(&header(at_cap), 44 + at_cap));
        assert!(!pcm16_wav_header_is_measurable(
            &header(at_cap + 4),
            44 + at_cap + 4
        ));
        // Truncated: claimed data runs past the real file length.
        assert!(!pcm16_wav_header_is_measurable(&header(8), 48));
        // Unaligned: half a stereo frame is not a complete frame.
        assert!(!pcm16_wav_header_is_measurable(&header(6), 52));
    }

    #[test]
    fn pcm16_scratch_reader_rejects_truncated_and_over_cap_without_body() {
        fn chunk_with_claimed(id: &[u8; 4], payload: &[u8], claimed: u32) -> Vec<u8> {
            let mut out = id.to_vec();
            out.extend_from_slice(&claimed.to_le_bytes());
            out.extend_from_slice(payload);
            out
        }
        fn header_only(data_size: u32) -> Vec<u8> {
            let mut fmt = Vec::new();
            fmt.extend_from_slice(&1u16.to_le_bytes());
            fmt.extend_from_slice(&2u16.to_le_bytes());
            fmt.extend_from_slice(&48_000u32.to_le_bytes());
            fmt.extend_from_slice(&192_000u32.to_le_bytes());
            fmt.extend_from_slice(&4u16.to_le_bytes());
            fmt.extend_from_slice(&16u16.to_le_bytes());
            let mut wav = b"RIFF".to_vec();
            wav.extend_from_slice(&0u32.to_le_bytes());
            wav.extend_from_slice(b"WAVE");
            wav.extend_from_slice(&chunk_with_claimed(b"fmt ", &fmt, fmt.len() as u32));
            wav.extend_from_slice(&chunk_with_claimed(b"data", &[], data_size));
            wav
        }
        let dir = destination();
        let path = dir.join("scratch.wav");

        // Truncated data chunk: header claims 8 bytes, file holds 2.
        // The legacy reader clamped to the file and measured the
        // partial programme; the header must refuse it instead.
        let mut truncated = header_only(8);
        truncated.extend_from_slice(&[0u8, 0]);
        std::fs::write(&path, &truncated).unwrap();
        assert!(
            decode_pcm16_wav_file(&path).is_none(),
            "truncated data chunk must caption no outcome"
        );

        // Over-cap data chunk on a sparse file of the claimed size:
        // the file really is that long, so only the header cap (not
        // truncation) can refuse it — and the body must not be read
        // to decide (sparse body would cost a full allocation/read).
        let over_cap_bytes = (QUEUE_MEASURE_MAX_SAMPLES + 1_000_000) * 2;
        let scratch = dir.join(".hirari-queue-over.wav");
        {
            let mut sparse = header_only(over_cap_bytes as u32);
            sparse.resize(44, 0);
            std::fs::write(&scratch, &sparse).unwrap();
            let file = std::fs::OpenOptions::new()
                .write(true)
                .open(&scratch)
                .unwrap();
            file.set_len(44 + over_cap_bytes).unwrap();
        }
        let started = Instant::now();
        assert!(
            decode_pcm16_wav_file(&scratch).is_none(),
            "over-cap scratch must caption no outcome"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "over-cap header decision must not read the body"
        );
        // The encoder measure-only entry point over the same scratch
        // is likewise `None` (no suffix; core settle refuses honestly).
        let started = Instant::now();
        assert!(queue_encoder_loudness_outcome(None, &dir, -23.0, 16).is_none());
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "encoder measure-only over-cap must return promptly"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn queue_encoder_scratch_finder_requires_hidden_queue_wav() {
        let dir = destination();
        assert!(
            queue_encoder_scratch(&dir).is_none(),
            "empty output dir has no in-flight scratch"
        );
        std::fs::write(dir.join("queue-a.aiff"), b"final").unwrap();
        std::fs::write(dir.join(".hirari-single-1.wav"), b"other").unwrap();
        assert!(
            queue_encoder_scratch(&dir).is_none(),
            "single-export scratches and final files are not queue scratches"
        );
        let scratch = dir.join(".hirari-queue-1-2.wav");
        std::fs::write(&scratch, b"scratch").unwrap();
        assert_eq!(queue_encoder_scratch(&dir), Some(scratch));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn queue_encoder_outcome_prefers_exact_pending_scratch_over_newer_decoy() {
        // Round-35 P3: the core snapshot names the exact pending
        // scratch; a newer-mtime decoy scratch in the same directory
        // must never win over it (the caption would describe the
        // wrong programme), and a named-but-missing exact path
        // captions nothing rather than guessing a neighbour.
        use hirari_core_bridge::export::{measure_loudness_normalized_export_outcome, write_wav_pcm16};

        fn sine_wav(amp: f32) -> Vec<f32> {
            let mut samples = Vec::with_capacity(48_000 * 2);
            for frame in 0..48_000usize {
                let sample =
                    amp * (2.0 * std::f64::consts::PI * 1000.0 * frame as f64 / 48_000.0).sin()
                        as f32;
                samples.push(sample);
                samples.push(sample);
            }
            samples
        }

        let dir = destination();
        let exact = dir.join(".hirari-queue-exact.wav");
        let decoy = dir.join(".hirari-queue-decoy.wav");
        let exact_samples = sine_wav(0.05);
        let decoy_samples = sine_wav(0.4);
        write_wav_pcm16(&exact, &exact_samples, 48_000, 2).unwrap();
        // Written second: the decoy's mtime is the newest in the dir,
        // so the legacy mtime scan WOULD pick it.
        write_wav_pcm16(&decoy, &decoy_samples, 48_000, 2).unwrap();
        assert_eq!(queue_encoder_scratch(&dir), Some(decoy.clone()));

        // Expected from the PCM16-decoded samples (what the outcome
        // fn measures), not the pre-quantization floats.
        let (exact_decoded, exact_channels, exact_rate) = decode_pcm16_wav(&exact);
        let expected = measure_loudness_normalized_export_outcome(
            &exact_decoded,
            16,
            exact_rate,
            exact_channels,
            -23.0,
        )
        .expect("exact programme measures");
        let decoy_expected = measure_loudness_normalized_export_outcome(
            &decoy_samples,
            16,
            48_000,
            2,
            -23.0,
        )
        .expect("decoy programme measures");
        assert_ne!(
            expected.applied_db, decoy_expected.applied_db,
            "programmes must differ enough to tell the outcomes apart"
        );

        let via_exact =
            queue_encoder_loudness_outcome(Some(&exact), &dir, -23.0, 16).expect("exact outcome");
        assert_eq!(
            via_exact.applied_db, expected.applied_db,
            "exact pending scratch must win over the newer decoy"
        );
        assert_eq!(via_exact.achieved_lufs, expected.achieved_lufs);

        // Named-but-missing exact path: no neighbour guessing.
        let missing = dir.join(".hirari-queue-missing.wav");
        assert!(
            queue_encoder_loudness_outcome(Some(&missing), &dir, -23.0, 16).is_none(),
            "a named-but-missing exact scratch must caption no outcome"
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
}
