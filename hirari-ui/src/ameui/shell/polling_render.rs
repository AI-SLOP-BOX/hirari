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

/// Caption for a single-WAV bounce whose loudness normalization
/// succeeded, built from the achieved outcome so it claims only what
/// the gain actually did (round-30 P2-1):
/// * reached the target → "normalized to {target} LUFS ({db:+.1} dB)"
///   (byte-identical to the caption before this outcome existed);
/// * ceiling-capped → "normalized toward {target} LUFS —
///   ceiling-capped at {achieved:.1} LUFS ({db:+.1} dB)", naming the
///   loudness the capped gain landed on;
/// * unmeasured fallback (short / multichannel / out-of-range
///   programme the gated analyzer cannot measure) →
///   "peak-normalized to {ceiling} dBTP (loudness unmeasured)" —
///   a peak result carrying no LUFS claim at all.
fn loudness_normalized_caption(
    outcome: &hirari_core_bridge::export::LoudnessNormalizeOutcome,
    target_lufs: f32,
) -> String {
    if outcome.peak_normalized_fallback {
        format!(
            "Audio exported · peak-normalized to {} dBTP (loudness unmeasured)",
            outcome.ceiling_dbtp
        )
    } else if outcome.ceiling_capped {
        match outcome.achieved_lufs {
            Some(achieved_lufs) => format!(
                "Audio exported · normalized toward {target_lufs:.0} LUFS — ceiling-capped at {achieved_lufs:.1} LUFS ({applied_db:+.1} dB)",
                applied_db = outcome.applied_db
            ),
            // Unreachable by construction (capped outcomes are
            // measured), but an unmeasured outcome must never be
            // captioned with a LUFS claim.
            None => format!(
                "Audio exported · peak-normalized to {} dBTP (loudness unmeasured)",
                outcome.ceiling_dbtp
            ),
        }
    } else {
        format!(
            "Audio exported · normalized to {target_lufs:.0} LUFS ({applied_db:+.1} dB)",
            applied_db = outcome.applied_db
        )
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

/// The front queue job's loudness target when the job named `name`
/// asked for normalization as a WAV job. Non-WAV jobs normalize inside
/// their settle encode (core), so the poll only ever gains WAV jobs;
/// `None` (not normalized, wrong codec, unreadable snapshot) leaves
/// the settle exactly as it was.
fn export_queue_wav_job_loudness_target(core: &HirariCore, name: &str) -> Option<f32> {
    let snapshot: serde_json::Value =
        serde_json::from_str(&core.export_queue_snapshot_json()).unwrap_or_default();
    let jobs = snapshot["jobs"].as_array()?;
    let job = jobs.iter().find(|job| job["name"].as_str() == Some(name))?;
    if job["normalize"].as_bool() != Some(true) || job["codec"].as_str() != Some("WAV") {
        return None;
    }
    let target = job["lufs_target"].as_f64()? as f32;
    target.is_finite().then_some(target)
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
    outcome: String,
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
    /// caller captions the cancel).
    fn finish_single_export_encode(&self, core: &HirariCore) -> Option<Result<(), String>> {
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
        if let Some(preset) = crate::ameui::cards::queue_loudness_preset(core_ptr) {
            let (target, ceiling) = preset.limits();
            if let Err(error) = normalize_published_wav_loudness(&scratch, target, ceiling) {
                let _ = std::fs::remove_file(&scratch);
                return Some(Err(format!(
                    "loudness normalize refused: {}",
                    loudness_normalize_refusal(&error)
                )));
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
            Some(Ok(()))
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
                // published file now, before the job is confirmed. A
                // refusal removes the unnormalized file and settles
                // the job as failed instead of confirming audio that
                // never took the requested gain. Non-WAV jobs
                // normalize inside their settle encode (core).
                let mut queue_normalize_failure: Option<String> = None;
                if !self.audio_export_cancelling.get() {
                    if let Some((name, Some(destination))) = export_queue_current_run(core_ptr) {
                        if let Some(target) = export_queue_wav_job_loudness_target(&core, &name) {
                            let ceiling =
                                hirari_core_bridge::export::loudness_ceiling_for_target(target);
                            if let Err(error) =
                                normalize_published_wav_loudness(&destination, target, ceiling)
                            {
                                let _ = std::fs::remove_file(&destination);
                                queue_normalize_failure = Some(format!(
                                    "loudness normalize refused for {name}: {}",
                                    loudness_normalize_refusal(&error)
                                ));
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
                    } else if settled.finished_all {
                        let message = format!(
                            "Export queue finished: {} file(s) in {}",
                            settled.completed,
                            settled.output_dir.display()
                        );
                        self.render_caption.set(message.clone());
                        self.set_transport_feedback(message);
                    } else {
                        self.render_caption.set(format!(
                            "Exported queue job {}/{}: {}",
                            settled.index, settled.total, settled.name
                        ));
                    }
                } else if let Some(encoded) = self.finish_single_export_encode(&core) {
                    // Single encoder-format export: the bounce just
                    // finished into scratch; encode it to the chosen
                    // destination now (consuming the scratch either
                    // way) and caption from the encode outcome — a
                    // failed encode is never reported as exported.
                    match encoded {
                        Ok(()) => self.render_caption.set("Audio exported".to_owned()),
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
                    // the LUFS target was reached.
                    let caption = match (
                        crate::ameui::cards::queue_loudness_preset(core_ptr),
                        self.audio_export_destination.get(),
                    ) {
                        (Some(preset), Some(destination)) => {
                            let (target, ceiling) = preset.limits();
                            match normalize_published_wav_loudness(&destination, target, ceiling) {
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
}
