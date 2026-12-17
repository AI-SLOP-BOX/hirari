//! Recording preview/arm/recovery entry points, split out of
//! hirari_core_recording_methods.rs.
use super::*;

/// Owns a repaired copy until it has been attached to a project.
pub struct PreparedRecordingRecovery {
    path: Option<std::path::PathBuf>,
    frames: u64,
    managed_source: Option<(PathBuf, recording_stream::CaptureLease)>,
}

impl Drop for PreparedRecordingRecovery {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub(super) struct StoppedRecordingTake {
    pub(super) region: recording_session::RecordingPreviewRegion,
    pub(super) path: std::path::PathBuf,
    pub(super) frames: u64,
    pub(super) cycle_range: Option<(u64, u64)>,
    pub(super) lease: recording_stream::CaptureLease,
}

impl HirariCore {
    /// Prepares a recording session without opening the spool writer yet.
    /// This makes the Armed state observable and lets the UI validate the
    /// capture format before audio input is accepted.
    pub fn arm_recording_capture(
        &self,
        sample_rate: f32,
        channels: u16,
        max_frames: usize,
    ) -> anyhow::Result<()> {
        let mut slot = self
            .recording_session
            .lock()
            .map_err(|_| anyhow::anyhow!("recording session lock poisoned"))?;
        if let Some(session) = slot.as_mut() {
            if !session.configuration_matches(sample_rate, channels, max_frames) {
                return Err(anyhow::anyhow!(
                    "recording format changed; restart the recording session"
                ));
            }
            if !session.arm() {
                return Err(anyhow::anyhow!("recording session cannot be armed"));
            }
            return Ok(());
        }
        let mut session =
            recording_session::RecordingSession::try_new(sample_rate, channels, max_frames)
                .map_err(|error| anyhow::anyhow!("recording session setup failed: {error:?}"))?;
        if !session.arm() {
            return Err(anyhow::anyhow!("recording session cannot be armed"));
        }
        *slot = Some(session);
        Ok(())
    }

    /// Starts a bounded preview recording session. Audio input blocks must be
    /// supplied by the platform driver through `append_recording_preview`.
    /// The UI must not mark recording active until this method succeeds.
    /// Measured input latency in sample frames (device + unit properties
    /// plus one callback buffer), or zero when unmeasured. Recordings
    /// arriving through the input path are late by this much.
    pub(crate) fn input_latency_frames(&self, sample_rate: f32) -> u64 {
        let seconds = self.io_latency_seconds();
        if seconds.is_finite() && sample_rate.is_finite() && sample_rate > 0.0 {
            (seconds * f64::from(sample_rate)).round().max(0.0) as u64
        } else {
            0
        }
    }

    pub fn start_recording_preview(
        &self,
        sample_rate: f32,
        channels: u16,
        max_frames: usize,
        start_sample: u64,
    ) -> anyhow::Result<()> {
        // Input audio arrives late by the measured I/O latency; start the
        // session early so captured regions align with the playhead.
        let start_sample = start_sample.saturating_sub(self.input_latency_frames(sample_rate));
        self.start_capture_session(sample_rate, channels, max_frames, true, |session| {
            session.start(start_sample)
        })
    }

    /// Appends a validated interleaved block to the active preview session.
    /// This bridge method is intentionally explicit and should be fed by a
    /// preallocated driver queue rather than called directly from a callback
    /// that cannot tolerate a mutex.
    pub fn append_recording_preview(&self, input: &[f32]) -> anyhow::Result<()> {
        let mut slot = self
            .recording_session
            .lock()
            .map_err(|_| anyhow::anyhow!("recording session lock poisoned"))?;
        let session = slot
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("recording session is not active"))?;
        session
            .append_interleaved(input)
            .map_err(|error| anyhow::anyhow!("recording input rejected: {error:?}"))
    }

    /// Polls one non-realtime input block from the driver queue and appends it
    /// to the active recording session. No Rust code runs on the audio
    /// callback; this method is intended for a worker/UI timer. The block comes
    /// straight from `audio_driver_host`, which owns the planar scratch and the
    /// interleaving, so no C++ buffer is involved.
    pub fn poll_recording_preview(&self) -> anyhow::Result<bool> {
        // The dedicated poller owns the input queue once started; calling
        // into it here as well would split blocks across two consumers.
        if self
            .recorder_poller_started
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return Ok(false);
        }
        if self.is_silent_audio_fallback() {
            return Err(anyhow::anyhow!(
                "native audio input is unavailable; use an audio device before polling recording"
            ));
        }
        recorder_poll_once(&self.recording_session, self.driver_handle())
    }

    pub(crate) fn discard_pending_recording_input(&self) {
        crate::audio_driver_host::discard_pending_input(self.driver_handle());
    }

    /// Stops the preview session and returns the immutable captured region.
    pub fn stop_recording_preview(
        &self,
    ) -> anyhow::Result<recording_session::RecordingPreviewRegion> {
        Ok(self.stop_recording_take()?.region)
    }

    pub(super) fn stop_recording_take(&self) -> anyhow::Result<StoppedRecordingTake> {
        let mut slot = self
            .recording_session
            .lock()
            .map_err(|_| anyhow::anyhow!("recording session lock poisoned"))?;
        let session = slot
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("recording session is not active"))?;
        let cycle_range = session.cycle_range();
        let pending = session.begin_stop()
            .map_err(|error| anyhow::anyhow!("recording session stop failed: {error:?}"))?;
        let (completed, lease) = pending.finish();
        let region = session.complete_stop(completed)
            .map_err(|error| anyhow::anyhow!("recording session stop failed: {error:?}"))?;
        let path = session
            .last_spool_path()
            .ok_or_else(|| anyhow::anyhow!("finalized recording has no spool path"))?
            .to_path_buf();
        let frames = session.captured_frame_count();
        Ok(StoppedRecordingTake { region, path, frames, cycle_range, lease })
    }

    /// Publishes the full disk capture as a project region.
    pub fn commit_recording_preview_to_track(
        &self,
        track_id: u32,
        project_path: Option<&str>,
    ) -> anyhow::Result<usize> {
        let take = self.stop_recording_take()?;

        let sequence = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| anyhow::anyhow!("recording timestamp unavailable: {error}"))?
            .as_nanos();
        let file_name = format!("hirari-recording-{}-{sequence}.wav", std::process::id());
        let path = recording_stream::recording_output_directory(project_path)?.join(file_name);
        recording_stream::publish_recording_copy(&take.path, &path)
            .map_err(|error| anyhow::anyhow!("recording spool publish failed: {error:?}"))?;

        let imported = self.engine_opt().is_some_and(|engine| {
            engine.add_region(track_id, &path.to_string_lossy(), take.region.start_sample as f64)
        });
        if !imported {
            let _ = std::fs::remove_file(&path);
            anyhow::bail!("recording region import failed; original take: {}", take.path.display());
        }
        if let Ok(mut slot) = self.recording_session.lock() {
            if let Some(session) = slot.as_mut().filter(|session| {
                session.last_spool_path() == Some(take.path.as_path())
            }) {
                if session.mark_committed() {
                    session.rebase_last_spool_path(path.clone());
                } else {
                    log::warn!(
                        "Recording {} was imported but could not be marked committed; \
                         keeping the unsaved capture bookkeeping",
                        take.path.display()
                    );
                }
            }
        }
        self.remember_unsaved_capture(take.path, vec![path], take.lease);
        Ok(take.frames.min(usize::MAX as u64) as usize)
    }

    pub fn recording_preview_active(&self) -> bool {
        self.capture_bounce_session().map_or(false, |session| session.recording_reserved())
    }

    pub fn recording_preview_waveform(&self, point_count: usize) -> Vec<f32> {
        self.recording_session
            .lock()
            .ok()
            .and_then(|slot| {
                slot.as_ref()
                    .map(|session| session.waveform_points(point_count))
            })
            .unwrap_or_default()
    }

    pub fn recording_capture_spool_path(&self) -> Option<String> {
        self.recording_session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|session| session.last_spool_path())
            .map(|path| path.to_string_lossy().into_owned())
    }

    pub fn recording_recovery_candidates_json(&self) -> String {
        serde_json::to_string(&Self::find_recording_recovery_candidates())
            .unwrap_or_else(|_| "[]".to_owned())
    }

    pub fn find_recording_recovery_candidates() -> Vec<std::path::PathBuf> {
        Self::find_recording_recovery_candidates_diagnostic().candidates
    }

    /// Like `find_recording_recovery_candidates`, but keeps scan
    /// failures visible instead of collapsing them into an empty list: a
    /// storage-root/`read_dir` error lands in `root_error`, and candidates
    /// that look recoverable but cannot be opened are counted in
    /// `dropped_count`. Partial results from a directory that did scan are
    /// still returned alongside the error.
    pub fn find_recording_recovery_candidates_diagnostic(
    ) -> recording_stream::RecoverableSpoolsDiagnostic {
        let mut diagnostic =
            recording_stream::recoverable_spools_diagnostic(std::env::temp_dir());
        match recording_stream::recording_storage_root() {
            Ok(root) => {
                let directory = root.join("Capture Spools");
                diagnostic.absorb(recording_stream::recoverable_spools_diagnostic(&directory));
                diagnostic.absorb(recording_stream::recoverable_managed_captures_diagnostic(
                    &directory,
                ));
            }
            Err(error) => {
                if diagnostic.root_error.is_none() {
                    diagnostic.root_error = Some(error.to_string());
                }
            }
        }
        diagnostic.candidates.sort();
        diagnostic.candidates.dedup();
        diagnostic
    }

    pub fn recover_recording_spool_to_track(
        &self,
        spool_path: &str,
        track_id: u32,
    ) -> anyhow::Result<u64> {
        self.import_prepared_recording(Self::prepare_recording_recovery(spool_path)?, track_id)
    }

    /// Copies and repairs a spool without touching the live project or engine.
    pub fn prepare_recording_recovery(spool_path: &str) -> anyhow::Result<PreparedRecordingRecovery> {
        Self::prepare_recording_recovery_for_project(spool_path, None)
    }

    /// Places the repaired copy in durable storage for the requesting project.
    pub fn prepare_recording_recovery_for_project(
        spool_path: &str,
        project_path: Option<&str>,
    ) -> anyhow::Result<PreparedRecordingRecovery> {
        let requested = Path::new(spool_path);
        let temp_root = std::env::temp_dir().canonicalize().ok();
        let managed_root = recording_stream::recording_storage_root()
            .and_then(|path| path.join("Capture Spools").canonicalize())
            .ok();
        let invalid = || anyhow::anyhow!("recording recovery candidate is invalid");
        let source = requested.canonicalize().map_err(|_| invalid())?;
        let new_capture = recording_stream::is_managed_capture(&source);
        let managed = managed_root.as_deref().is_some_and(|root| source.parent() == Some(root));
        let legacy = source.file_name().and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".wav.part"))
            && (managed || temp_root.as_deref().is_some_and(|root| source.starts_with(root)));
        let managed_source = if new_capture && managed {
            let lease = recording_stream::lease_managed_capture(&source)
                .map_err(|error| anyhow::anyhow!("recording recovery is unavailable: {error}"))?;
            Some((source.clone(), lease))
        } else if !new_capture && legacy {
            None
        } else {
            return Err(invalid());
        };
        let recovered = recording_stream::recording_output_directory(project_path)?.join(format!(
            "hirari-recovered-recording-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| anyhow::anyhow!("clock unavailable: {error}"))?
                .as_nanos()
        ));
        let frames = recording_stream::copy_recovered_recording(&source, &recovered)
            .map_err(|error| anyhow::anyhow!("recording spool recovery failed: {error:?}"))?;
        Ok(PreparedRecordingRecovery { path: Some(recovered), frames, managed_source })
    }

    /// Connects the repaired copy to the live engine on its owning thread.
    pub fn import_prepared_recording(
        &self,
        mut prepared: PreparedRecordingRecovery,
        track_id: u32,
    ) -> anyhow::Result<u64> {
        let path = prepared
            .path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("prepared recording has no file (already imported?)"))?;
        let imported = self.engine_opt().is_some_and(|engine| {
            engine.add_region(track_id, path.to_string_lossy().as_ref(), 0.0)
        });
        if !imported {
            return Err(anyhow::anyhow!("recovered recording could not be imported"));
        }
        self.keep_recovered_recording(&mut prepared);
        Ok(prepared.frames)
    }

    /// Queues decode of the repaired copy at an exact captured timeline position.
    pub fn queue_prepared_recording(
        &self,
        prepared: &PreparedRecordingRecovery,
        track_id: u32,
        start_sample: u64,
    ) -> u64 {
        let Some(path) = prepared.path.as_ref().and_then(|path| path.to_str()) else {
            return 0;
        };
        self.engine_opt()
            .map_or(0, |engine| engine.queue_region_import(track_id, path, start_sample))
    }

    /// Keeps the repaired file alive until the decoder has released it.
    pub fn finish_prepared_recording(
        &self,
        prepared: &mut PreparedRecordingRecovery,
        ticket: u64,
        commit: bool,
    ) -> Option<anyhow::Result<u64>> {
        let Some(engine) = self.engine_opt() else {
            return Some(Err(anyhow::anyhow!("audio engine is unavailable")));
        };
        let status = if commit {
            engine.complete_region_import(ticket)
        } else {
            unsafe {
                crate::region_jobs::discard_region_import(
                    crate::get_unified_engine(engine).host(),
                    ticket,
                )
            }
        };
        match status {
            0 => None,
            1 => {
                self.keep_recovered_recording(prepared);
                Some(Ok(prepared.frames))
            }
            // Name the settle stage so an intermittent import failure
            // (see hirari#13) identifies itself in the caption instead
            // of surfacing one generic message for every cause:
            // 2 = decode failed or commit refused, 3 = unknown ticket.
            2 => Some(Err(anyhow::anyhow!(
                "recovered recording could not be imported (status 2: decode or commit failed)"
            ))),
            3 => Some(Err(anyhow::anyhow!(
                "recovered recording could not be imported (status 3: unknown import ticket)"
            ))),
            other => Some(Err(anyhow::anyhow!(
                "recovered recording could not be imported (status {other})"
            ))),
        }
    }

    fn keep_recovered_recording(&self, prepared: &mut PreparedRecordingRecovery) {
        if let Some(path) = prepared.path.take() {
            if let Some((source, lease)) = prepared.managed_source.take() {
                self.remember_unsaved_capture(source, vec![path], lease);
            }
        }
    }

    pub fn recording_capture_frame_count(&self) -> u64 {
        self.recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.captured_frame_count()))
            .unwrap_or(0)
    }

    /// Start sample of the most recently finalized capture. This remains
    /// available after the take is committed so arrangement and comping
    /// metadata can share the exact same timeline origin.
    pub fn recording_capture_start_sample(&self) -> u64 {
        self.recording_session
            .lock()
            .ok()
            .and_then(|slot| {
                slot.as_ref()
                    .and_then(|session| session.last_region())
                    .map(|region| region.start_sample)
            })
            .unwrap_or(0)
    }

    /// Snapshot of the independent punch points. Either point may be
    /// unset while punch is disabled.
    pub(crate) fn punch_points_snapshot(&self) -> PunchPoints {
        *self.punch_points.lock_recover()
    }

    /// Installs punch points without the live-setter guards. Used by
    /// project load finalization and load rollback, which restore the
    /// document's exact state (the document was validated on admission,
    /// so an enabled pair is ordered and complete).
    pub(crate) fn restore_punch_points(
        &self,
        start_sample: Option<u64>,
        end_sample: Option<u64>,
        enabled: bool,
    ) {
        let mut points = self.punch_points.lock_recover();
        *points = PunchPoints {
            start_sample,
            end_sample,
            enabled,
        };
    }

    pub fn punch_start_sample(&self) -> Option<u64> {
        self.punch_points_snapshot().start_sample
    }

    pub fn punch_end_sample(&self) -> Option<u64> {
        self.punch_points_snapshot().end_sample
    }

    pub fn is_punch_enabled(&self) -> bool {
        self.punch_points_snapshot().enabled
    }

    /// Sets the independent punch-in/out points, mirroring
    /// `set_cycle_range`: refused while a recording capture is active,
    /// and an enabled punch requires an ordered, non-empty pair. A
    /// refused call leaves the previous points untouched. Either point
    /// may be unset while punch is disabled (draft locators).
    pub fn set_punch_points(
        &self,
        start_sample: Option<u64>,
        end_sample: Option<u64>,
        enabled: bool,
    ) -> bool {
        if self.recording_preview_active()
            || !PunchPoints::accepts(start_sample, end_sample, enabled)
        {
            return false;
        }
        self.restore_punch_points(start_sample, end_sample, enabled);
        if let Some(engine) = self.engine_opt() {
            engine.mark_project_state_changed();
        }
        true
    }

    /// Plain-sample twin of `set_punch_points`, mirroring the
    /// `set_cycle_range(start, end, enabled)` shape.
    pub fn set_punch_range(&self, start_sample: u64, end_sample: u64, enabled: bool) -> bool {
        self.set_punch_points(Some(start_sample), Some(end_sample), enabled)
    }

    pub fn set_punch_points_diagnostic_json(
        &self,
        start_sample: Option<u64>,
        end_sample: Option<u64>,
        enabled: bool,
    ) -> String {
        if self.recording_preview_active() {
            return serde_json::json!({
                "ok": false,
                "code": "recording_active",
                "retryable": true,
                "start_sample": start_sample,
                "end_sample": end_sample,
                "enabled": enabled,
            })
            .to_string();
        }
        if !PunchPoints::accepts(start_sample, end_sample, enabled)
            || !self.set_punch_points(start_sample, end_sample, enabled)
        {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_punch_range",
                "retryable": false,
                "start_sample": start_sample,
                "end_sample": end_sample,
                "enabled": enabled,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "set_punch_points",
            "enabled": enabled,
            "start_sample": start_sample,
            "end_sample": end_sample,
        })
        .to_string()
    }

    pub fn recording_lifecycle(&self) -> recording_session::RecordingLifecycle {
        self.recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.lifecycle()))
            .unwrap_or(recording_session::RecordingLifecycle::Idle)
    }

    pub fn recording_lifecycle_label(&self) -> &'static str {
        self.recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.lifecycle_label()))
            .unwrap_or("Idle")
    }

    pub fn recording_take_count(&self) -> usize {
        self.recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.take_count()))
            .unwrap_or(0)
    }

    pub fn active_recording_take(&self) -> usize {
        self.recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.active_take()))
            .unwrap_or(0)
    }

    pub fn select_recording_take(&self, index: usize) -> bool {
        self.recording_session
            .lock()
            .ok()
            .and_then(|mut slot| slot.as_mut().map(|session| session.select_take(index)))
            .unwrap_or(false)
    }

    pub fn select_recording_take_diagnostic_json(&self, index: usize) -> String {
        let result = match self.recording_session.lock() {
            Err(_) => crate::bridge_error::BridgeError::new(
                "recording_session_unavailable",
                "recording session lock is poisoned",
            )
            .retryable(true),
            Ok(mut slot) => match slot.as_mut() {
                None => crate::bridge_error::BridgeError::new(
                    "recording_session_inactive",
                    "no recording session is active",
                ),
                Some(session) => {
                    if session.select_take(index) {
                        return format!("{{\"ok\":true,\"take_index\":{index}}}");
                    }
                    crate::bridge_error::BridgeError::new(
                        "recording_take_not_found",
                        "recording take index was rejected",
                    )
                    .object(format!("recording-take:{index}"))
                }
            },
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
}

/// One decoded note message from the shared CoreMIDI input stream.
#[derive(Clone, Copy)]
enum MidiRecordingMessage {
    NoteOn {
        channel: u8,
        pitch: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        pitch: u8,
    },
}

/// One packet of the `poll_midi_input_json` wire shape. The recording
/// session and the UI's MIDI LEARN retrospective buffer consume this
/// same shape; neither owns a separate CoreMIDI consumer.
#[derive(Clone, serde::Deserialize)]
struct MidiRecordingPacket {
    source_unique_id: i32,
    #[serde(default)]
    host_time: u64,
    data_hex: String,
}

#[derive(Clone, Copy)]
struct MidiRecordingOpenNote {
    /// Folded timeline position of the note-on: its absolute sample
    /// without a cycle, its cycle-mapped sample with one.
    mapped_start_sample: u64,
    /// Unwrapped pass the note-on belongs to (0 without a cycle).
    pass_index: u64,
    velocity: u8,
}

/// Transport MIDI recording session (round-14 P1-2, v1).
///
/// Stream arbitration: the CoreMIDI host queue behind
/// `poll_midi_input_json` is a destructive single-consumer drain
/// (`pop_front` in `mac_midi_host`). While this session is active it
/// owns that drain through [`HirariCore::poll_midi_recording`]; the UI
/// transport poll runs before the MIDI LEARN poll each tick, so the
/// learn panel (and its retrospective insert, which can only replay
/// events buffered before recording started) never double-consumes a
/// packet. When no MIDI recording is active `poll_midi_recording`
/// drains nothing and the learn panel owns the stream as before.
///
/// Commit semantics: notes are captured against the host-timestamp
/// origin taken at start (the retrospective buffer's machinery) and
/// landed on the armed track(s) as [`MidiNoteContract`] rows in one
/// undo transaction at stop. An empty capture commits nothing and
/// records no undo entry. Punch mirrors the audio capture session:
/// note-ons before `punch_in` are dropped, capture auto-stops at
/// `punch_out`, and note lengths clamp at `punch_out`.
///
/// Cycle recording folds every pass back onto the cycle span, mirroring
/// the audio batch's pass split (`place_recording_cycle_takes`): the
/// first pass keeps the segment from the record start to the cycle end
/// at its played positions, and each later pass lands at
/// `cycle_start + (position - cycle_end) % cycle_len`. Pass boundaries
/// are tracked on the unwrapped sample position (`start_sample +
/// elapsed`), never on transport playhead reads, so a wrap can neither
/// stall nor double-count a pass. Punch applies per pass in folded
/// coordinates: pre-punch-in notes drop on every pass, lengths clamp at
/// `punch_out`, and notes still open at a pass boundary close at the
/// pass end instead of bleeding into the next pass. With a cycle,
/// punch-out never auto-stops the take — recording runs until transport
/// stop (Cubase behavior); without a cycle, punch-out auto-stops as
/// before.
///
/// All passes land in the single track-scoped lane (`region_id` 0) in
/// the one commit transaction. Comp support state (batches 420-421):
/// * Registry: lane takes (`Take::lane`, one `{track, region_id: 0}`
///   binding) register/audit/save/restore like audio takes; the
///   commit stamps each note's `take_id` from the retained per-pass
///   partition and registers one lane take per (track, pass) after
///   the commit lands (bundled into the same undo step).
/// * Playback: the publish-layer filter
///   (`midi_note_audible_under_comp`) mutes lane-tagged notes whose
///   start a lane segment assigns to another take, at every publish
///   funnel (edits, undo/redo reconcile, load restore — all repack
///   through the same filtered pack). With no lane segments every
///   pass still plays (folded behavior).
/// * Save: notes stay `region_id == 0` (no synthetic per-pass
///   regions needed); takes persist as document comp takes.
/// * UI: `attach_comp_takes` still clears MIDI clips and the canvas
///   lane/swipe surface is audio-clip based — the remaining follow-up
///   is the arrange-canvas lane attach for MIDI clips, after which
///   segment painting reaches the filter above. Until then passes
///   overlap on the cycle span until a take is selected.
///
/// Live audition (hearing external notes through a track's instrument
/// while not recording) is wired since round-15 P1-1: the engine
/// block owns a bounded live-MIDI queue drained in staging — after
/// the block-head clear and after timeline staging, so a queued
/// message survives the clear and expands through the same
/// articulation note path as a timeline note — and pending live MIDI
/// primes the graph while the transport is stopped.
/// [`HirariCore::feed_live_midi_audition_json`] is the control-side
/// feed; the UI transport poll is its single drainer when neither a
/// MIDI recording nor the learn panel owns the CoreMIDI stream
/// (their arbitration above is unchanged), and the wrapper refuses
/// messages the track's input-monitor mode does not admit.
pub(crate) struct MidiRecordingSession {
    track_ids: Vec<u32>,
    start_sample: u64,
    start_host_time: u64,
    /// Host times are not mach-clock readable (synthetic/test feed on
    /// non-mac hosts, whose `midi_host_time_now` is 0): elapsed samples
    /// then use nanosecond arithmetic on the packet timestamps, and
    /// the first fed packet adopts the origin.
    synthetic_host_time: bool,
    last_host_time: u64,
    punch_in: Option<u64>,
    punch_out: Option<u64>,
    /// Enabled cycle `(start, end)` in samples, normalized at start
    /// (ordered, record start before the end). `None` is the legacy
    /// single-pass session.
    cycle_range: Option<(u64, u64)>,
    /// Elapsed samples of the most recently fed packet, for
    /// pass-boundary crossing detection between packets.
    last_elapsed_samples: u64,
    active: bool,
    auto_stop_requested: bool,
    running_status: HashMap<i32, Option<u8>>,
    open_notes: HashMap<(i32, u8, u8), std::collections::VecDeque<MidiRecordingOpenNote>>,
    notes: Vec<MidiNoteContract>,
    /// Unwrapped pass index per entry in `notes` (index-aligned,
    /// pushed in `push_completed`): the per-pass partition of the
    /// captured take before folding. Consumed at commit to stamp
    /// lane take ids (batch 420) and retained in
    /// `last_committed_note_passes` for inspection.
    note_passes: Vec<u64>,
    last_committed_notes: usize,
    /// Pass index per committed note from the most recent stopped
    /// session, index-aligned with that commit's note order.
    last_committed_note_passes: Vec<u64>,
}

impl MidiRecordingSession {
    fn elapsed_samples(&self, core: &HirariCore, host_time: u64) -> u64 {
        if host_time <= self.start_host_time {
            return 0;
        }
        let sample_rate = core.get_sample_rate();
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return 0;
        }
        let nanosecond_elapsed = (((host_time - self.start_host_time) as f64 * sample_rate)
            / 1_000_000_000.0)
            .round()
            .max(0.0) as u64;
        if self.synthetic_host_time {
            return nanosecond_elapsed;
        }
        let delta = core.midi_host_time_delta_samples(
            self.start_host_time,
            host_time,
            sample_rate,
        );
        if delta > 0 {
            return delta;
        }
        // The delta helper returns 0 for every pair when the host
        // clock is unavailable (non-mac); sub-sample deltas on a live
        // mach clock stay 0 rather than being read as nanoseconds.
        if core.midi_host_time_now() == 0 {
            nanosecond_elapsed
        } else {
            0
        }
    }

    /// Unwrapped pass index for an absolute sample: pass 0 runs from
    /// the record start to the cycle end, later passes span one cycle
    /// each. Without a cycle everything is pass 0.
    fn pass_index_of(&self, absolute_sample: u64) -> u64 {
        match self.cycle_range {
            Some((cycle_start, cycle_end)) if absolute_sample >= cycle_end => {
                1 + (absolute_sample - cycle_end) / (cycle_end - cycle_start)
            }
            _ => 0,
        }
    }

    /// Folded timeline position of an absolute sample: identity before
    /// the cycle end (so the first pass keeps a pre-cycle segment at its
    /// played positions, like the audio batch's first take), modulo the
    /// cycle span afterwards.
    fn mapped_position(&self, absolute_sample: u64) -> u64 {
        match self.cycle_range {
            Some((cycle_start, cycle_end)) if absolute_sample >= cycle_end => {
                cycle_start + (absolute_sample - cycle_end) % (cycle_end - cycle_start)
            }
            _ => absolute_sample,
        }
    }

    /// Mapped end a note may reach: the pass end (the cycle end, or
    /// unbounded without a cycle), clamped at `punch_out` when set.
    fn end_limit(&self) -> u64 {
        let pass_end = self.cycle_range.map_or(u64::MAX, |(_, end)| end);
        self.punch_out
            .map_or(pass_end, |punch_out| pass_end.min(punch_out))
    }

    /// Mapped end for a note closed by an event at `event_absolute`:
    /// events from a later pass close the note at its own pass limit.
    fn mapped_end_for(&self, note: &MidiRecordingOpenNote, event_absolute: u64) -> u64 {
        let limit = self.end_limit();
        if self.pass_index_of(event_absolute) > note.pass_index {
            return limit;
        }
        self.mapped_position(event_absolute).min(limit)
    }

    /// Passes elapsed up to an unwrapped stop sample: 1 without a cycle,
    /// otherwise one per started pass (a stop exactly on a boundary
    /// still belongs to the pass it completes).
    fn passes_elapsed_at(&self, stop_absolute: u64) -> u64 {
        match self.cycle_range {
            Some((cycle_start, cycle_end)) if stop_absolute > cycle_end => {
                2 + (stop_absolute - 1 - cycle_end) / (cycle_end - cycle_start)
            }
            _ => 1,
        }
    }

    fn end_note(&mut self, source_id: i32, channel: u8, pitch: u8, end_absolute_sample: u64) {
        let key = (source_id, channel, pitch);
        let Some(note) = self.open_notes.get_mut(&key).and_then(|queue| queue.pop_front())
        else {
            return;
        };
        if self.open_notes.get(&key).is_some_and(|queue| queue.is_empty()) {
            self.open_notes.remove(&key);
        }
        let length_samples = self
            .mapped_end_for(&note, end_absolute_sample)
            .saturating_sub(note.mapped_start_sample)
            .max(1);
        self.push_completed(channel, pitch, note, length_samples);
    }

    fn finish_open_notes(&mut self, stop_absolute_sample: u64) {
        let open = std::mem::take(&mut self.open_notes);
        for ((_, channel, pitch), queue) in open {
            for note in queue {
                let length_samples = self
                    .mapped_end_for(&note, stop_absolute_sample)
                    .saturating_sub(note.mapped_start_sample)
                    .max(1);
                self.push_completed(channel, pitch, note, length_samples);
            }
        }
    }

    fn push_completed(
        &mut self,
        channel: u8,
        pitch: u8,
        note: MidiRecordingOpenNote,
        length_samples: u64,
    ) {
        for track_id in &self.track_ids {
            self.note_passes.push(note.pass_index);
            self.notes.push(MidiNoteContract {
                track_id: *track_id,
                region_id: 0,
                pitch,
                midi_channel: channel,
                articulation: 0,
                velocity: note.velocity.clamp(1, 127),
                start_sample: note.mapped_start_sample,
                length_samples: length_samples.max(1),
                lyric: String::new(),
                phoneme: String::new(),
                pitch_curve_cents: Vec::new(),
                vibrato_depth_cents: 0,
                vibrato_rate_millihz: 5_000,
                portamento_samples: 0,
                probability: 100,
                repeat_count: 1,
                take_id: 0,
                voice: 0,
                grace: false,
                stem_up: None,
                fermata: false,
                volta: 0,
                slur_start: false,
                slur_end: false,
                hairpin: 0,
                breath: false,
                ottava: 0,
                ornament: 0,
                arpeggio: false,
                tremolo: 0,
                gliss_start: false,
                gliss_end: false,
                cue: false,
                harmonic: false,
                fingering: 0,
                let_ring: false,
                slash_head: false,
                string_number: 0,
                parenthesized: false,
                note_expression: Vec::new(),
            });
        }
    }
}

/// Decode note messages from one packet, mirroring the UI learn
/// poll's running-status handling. Other messages only advance the
/// running-status state; they are not recording material.
fn decode_midi_recording_messages(
    data_hex: &str,
    running_status: &mut Option<u8>,
) -> Vec<MidiRecordingMessage> {
    let bytes = data_hex
        .as_bytes()
        .chunks_exact(2)
        .filter_map(|pair| {
            let high = (pair[0] as char).to_digit(16)?;
            let low = (pair[1] as char).to_digit(16)?;
            Some(((high << 4) | low) as u8)
        })
        .collect::<Vec<_>>();
    let mut events = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte >= 0xf8 {
            index += 1;
            continue;
        }
        if byte >= 0x80 {
            if byte >= 0xf0 {
                *running_status = None;
                index += 1;
                while index < bytes.len() && bytes[index] < 0x80 {
                    index += 1;
                }
                continue;
            }
            *running_status = Some(byte);
            index += 1;
            continue;
        }
        let Some(status) = *running_status else {
            index += 1;
            continue;
        };
        let kind = status & 0xf0;
        let data_len = if matches!(kind, 0xc0 | 0xd0) { 1 } else { 2 };
        if index + data_len > bytes.len() {
            break;
        }
        let data1 = bytes[index];
        let data2 = if data_len == 2 { bytes[index + 1] } else { 0 };
        if data1 < 128 && data2 < 128 {
            let channel = status & 0x0f;
            match kind {
                0x80 => events.push(MidiRecordingMessage::NoteOff {
                    channel,
                    pitch: data1,
                }),
                0x90 if data2 > 0 => events.push(MidiRecordingMessage::NoteOn {
                    channel,
                    pitch: data1,
                    velocity: data2,
                }),
                0x90 => events.push(MidiRecordingMessage::NoteOff {
                    channel,
                    pitch: data1,
                }),
                _ => {}
            }
        }
        index += data_len;
    }
    events
}

/// One raw channel-voice message for live audition: the wire bytes as
/// fed to the engine queue (notes, pitchbend, control change,
/// aftertouch, program change). Unlike the recording decoder above,
/// audition forwards every channel message, not only notes.
#[derive(Clone, Copy)]
struct LiveAuditionMessage {
    len: u8,
    data: [u8; 3],
}

/// Decodes channel-voice messages from one packet for live audition,
/// mirroring [`decode_midi_recording_messages`]' running-status
/// handling. System bytes are skipped; a split message at the packet
/// tail is dropped (the host packetizes whole messages in practice).
fn decode_live_audition_messages(
    data_hex: &str,
    running_status: &mut Option<u8>,
) -> Vec<LiveAuditionMessage> {
    let bytes = data_hex
        .as_bytes()
        .chunks_exact(2)
        .filter_map(|pair| {
            let high = (pair[0] as char).to_digit(16)?;
            let low = (pair[1] as char).to_digit(16)?;
            Some(((high << 4) | low) as u8)
        })
        .collect::<Vec<_>>();
    let mut events = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte >= 0xf8 {
            index += 1;
            continue;
        }
        if byte >= 0x80 {
            if byte >= 0xf0 {
                *running_status = None;
                index += 1;
                while index < bytes.len() && bytes[index] < 0x80 {
                    index += 1;
                }
                continue;
            }
            *running_status = Some(byte);
            index += 1;
            continue;
        }
        let Some(status) = *running_status else {
            index += 1;
            continue;
        };
        let kind = status & 0xf0;
        let data_len = if matches!(kind, 0xc0 | 0xd0) { 1 } else { 2 };
        if index + data_len > bytes.len() {
            break;
        }
        let data1 = bytes[index];
        let data2 = if data_len == 2 { bytes[index + 1] } else { 0 };
        if data1 < 128 && data2 < 128 {
            events.push(LiveAuditionMessage {
                len: (data_len + 1) as u8,
                data: [status, data1, data2],
            });
        }
        index += data_len;
    }
    events
}

/// Running status kept across audition feed calls, per
/// `(core, source)`: the live input stream is long-lived, so a
/// running-status packet sequence may span UI poll ticks. Keyed by
/// the core's address the way the UI shell's seen-scene table is.
/// Entries for retired cores are reaped when a new core reuses the
/// slot only by overwrite — a stale entry is inert because its key
/// no longer matches any live core's address check below.
thread_local! {
    static LIVE_AUDITION_RUNNING_STATUS: std::cell::RefCell<
        HashMap<(usize, i32), Option<u8>>,
    > = std::cell::RefCell::new(HashMap::new());
}

/// Input-quantize math for a captured take, mirroring
/// `quantize_track_midi` exactly (round-to-nearest grid target, then
/// move `strength` of the way there; lengths unchanged) so recording
/// commit and the piano-roll Q button agree note for note. Runs on
/// the take's local notes before the single commit transaction, so
/// quantized and unquantized takes share one undo step. `false` only
/// for an invalid grid/strength or a position outside `u64`.
fn quantize_midi_recording_notes(
    notes: &mut [MidiNoteContract],
    grid_samples: u64,
    strength: f32,
) -> bool {
    if grid_samples == 0 || !strength.is_finite() || !(0.0..=1.0).contains(&strength) {
        return false;
    }
    for note in notes.iter_mut() {
        let target = ((note.start_sample as f64 / grid_samples as f64).round()
            * grid_samples as f64) as u64;
        let position = note.start_sample as f64
            + (target as f64 - note.start_sample as f64) * strength as f64;
        if !position.is_finite() || position < 0.0 || position > u64::MAX as f64 {
            return false;
        }
        note.start_sample = position.round() as u64;
    }
    true
}

fn midi_recording_error_json(code: &str, message: &str, track_id: u32) -> String {
    serde_json::json!({
        "ok": false,
        "code": code,
        "message": message,
        "retryable": false,
        "track_id": track_id,
    })
    .to_string()
}

impl HirariCore {
    /// `(type, locked, frozen, record_armed)` for one track from the
    /// live layout, or `None` when the track does not exist. There is
    /// no track-level locked flag in the layout today; `frozen` is the
    /// track edit lock, and a future `locked` layout field is honored
    /// if present.
    fn midi_recording_layout_track(&self, track_id: u32) -> Option<(String, bool, bool, bool)> {
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        let tracks = match &layout {
            serde_json::Value::Array(tracks) => tracks.as_slice(),
            serde_json::Value::Object(object) => {
                object.get("tracks").and_then(|tracks| tracks.as_array())?
            }
            _ => return None,
        };
        let track = tracks.iter().find(|track| {
            track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(track_id))
        })?;
        Some((
            track
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            track
                .get("locked")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            track
                .get("frozen")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            track
                .get("record_armed")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
        ))
    }

    fn start_midi_recording_inner(
        &self,
        track_ids: &[u32],
        start_sample: u64,
        punch_in: Option<u64>,
        punch_out: Option<u64>,
        cycle_range: Option<(u64, u64)>,
    ) -> Result<(), (&'static str, String)> {
        if track_ids.is_empty()
            || track_ids.len() > 32
            || track_ids.contains(&0)
            || track_ids
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != track_ids.len()
        {
            return Err((
                "midi_recording_track_count_invalid",
                "MIDI recording needs 1 to 32 distinct armed MIDI tracks".to_owned(),
            ));
        }
        if let (Some(punch_in), Some(punch_out)) = (punch_in, punch_out) {
            if punch_out <= punch_in {
                return Err((
                    "midi_recording_punch_range_invalid",
                    "MIDI punch-out must be after punch-in".to_owned(),
                ));
            }
        }
        if punch_out.is_some_and(|punch_out| punch_out <= start_sample) {
            return Err((
                "midi_recording_punch_expired",
                "MIDI punch-out is at or before the record start".to_owned(),
            ));
        }
        // Cycle normalization mirrors the audio batch gate: an ordered
        // range the record start has not already passed enables cycling;
        // anything else is a plain single-pass session.
        let cycle_range =
            cycle_range.filter(|(start, end)| start < end && start_sample < *end);
        for &track_id in track_ids {
            let Some((track_type, locked, frozen, _record_armed)) =
                self.midi_recording_layout_track(track_id)
            else {
                return Err((
                    "midi_recording_track_not_found",
                    format!("MIDI recording track {track_id} does not exist"),
                ));
            };
            if !matches!(track_type.as_str(), "Midi" | "MIDI" | "Instrument") {
                return Err((
                    "midi_recording_track_not_midi",
                    format!("Track {track_id} is not a MIDI or Instrument track"),
                ));
            }
            if locked {
                return Err((
                    "midi_recording_track_locked",
                    format!("Track {track_id} is locked"),
                ));
            }
            if frozen {
                return Err((
                    "midi_recording_track_frozen",
                    format!("Track {track_id} is frozen"),
                ));
            }
        }
        {
            let slot = self
                .midi_recording_session
                .lock()
                .map_err(|_| {
                    (
                        "midi_recording_unavailable",
                        "MIDI recording session lock is poisoned".to_owned(),
                    )
                })?;
            if slot.as_ref().is_some_and(|session| session.active) {
                return Err((
                    "midi_recording_already_active",
                    "A MIDI recording is already active".to_owned(),
                ));
            }
        }
        let sample_rate = self.get_sample_rate();
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return Err((
                "midi_recording_invalid_sample_rate",
                "MIDI recording needs a valid project sample rate".to_owned(),
            ));
        }
        // Packets queued before this start belong to no capture: drain
        // and discard them so a note played before record cannot land
        // in the take. The learn panel's retrospective buffer keeps
        // only what it already consumed on earlier ticks.
        let _ = self.poll_midi_input_json();
        #[cfg(target_os = "macos")]
        if !self.start_midi_input() {
            return Err((
                "midi_input_unavailable",
                "CoreMIDI input could not be started".to_owned(),
            ));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = self.start_midi_input();
        let origin = self.midi_host_time_now();
        let session = MidiRecordingSession {
            track_ids: track_ids.to_vec(),
            start_sample,
            start_host_time: origin,
            synthetic_host_time: origin == 0,
            last_host_time: origin,
            punch_in,
            punch_out,
            cycle_range,
            last_elapsed_samples: 0,
            active: true,
            auto_stop_requested: false,
            running_status: HashMap::new(),
            open_notes: HashMap::new(),
            notes: Vec::new(),
            note_passes: Vec::new(),
            last_committed_notes: 0,
            last_committed_note_passes: Vec::new(),
        };
        let mut slot = self
            .midi_recording_session
            .lock()
            .map_err(|_| {
                (
                    "midi_recording_unavailable",
                    "MIDI recording session lock is poisoned".to_owned(),
                )
            })?;
        if slot.as_ref().is_some_and(|session| session.active) {
            return Err((
                "midi_recording_already_active",
                "A MIDI recording is already active".to_owned(),
            ));
        }
        *slot = Some(session);
        Ok(())
    }

    /// Starts transport MIDI recording on one track at the current
    /// playhead. Returns false (and starts nothing) for a missing,
    /// non-MIDI, locked, or frozen track; see the diagnostic twin for
    /// the refusal code.
    pub fn start_midi_recording(&self, track_id: u32) -> bool {
        self.start_midi_recording_inner(&[track_id], self.get_playhead(), None, None, None)
            .is_ok()
    }

    pub fn start_midi_recording_diagnostic_json(&self, track_id: u32) -> String {
        let start_sample = self.get_playhead();
        match self.start_midi_recording_inner(&[track_id], start_sample, None, None, None) {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "start_midi_recording",
                "track_ids": [track_id],
                "start_sample": start_sample,
            })
            .to_string(),
            Err((code, message)) => midi_recording_error_json(code, &message, track_id),
        }
    }

    /// Multi-track start with the transport's punch range (samples),
    /// mirroring `start_recording_capture_with_punch` for audio.
    pub fn start_midi_recording_tracks_diagnostic_json(
        &self,
        track_ids: &[u32],
        start_sample: u64,
        punch_in: Option<u64>,
        punch_out: Option<u64>,
    ) -> String {
        self.start_midi_recording_tracks_with_cycle_diagnostic_json(
            track_ids,
            start_sample,
            punch_in,
            punch_out,
            None,
        )
    }

    /// Multi-track start with punch and an optional cycle range
    /// `(start, end)` in samples. With a cycle, passes fold onto the
    /// cycle span (see the session docs), punch applies per pass, and
    /// punch-out no longer auto-stops the take.
    pub fn start_midi_recording_tracks_with_cycle_diagnostic_json(
        &self,
        track_ids: &[u32],
        start_sample: u64,
        punch_in: Option<u64>,
        punch_out: Option<u64>,
        cycle_range: Option<(u64, u64)>,
    ) -> String {
        // Normalized exactly as the session does, so the diagnostic
        // reports the cycle that will actually run.
        let cycle_range =
            cycle_range.filter(|(start, end)| start < end && start_sample < *end);
        match self.start_midi_recording_inner(
            track_ids,
            start_sample,
            punch_in,
            punch_out,
            cycle_range,
        ) {
            Ok(()) => {
                let mut value = serde_json::json!({
                    "ok": true,
                    "operation": "start_midi_recording",
                    "track_ids": track_ids,
                    "start_sample": start_sample,
                    "punch_in": punch_in,
                    "punch_out": punch_out,
                });
                if let Some((cycle_start, cycle_end)) = cycle_range {
                    value["cycle_start"] = cycle_start.into();
                    value["cycle_end"] = cycle_end.into();
                }
                value.to_string()
            }
            Err((code, message)) => midi_recording_error_json(
                code,
                &message,
                track_ids.first().copied().unwrap_or(0),
            ),
        }
    }

    /// Feed seam shared by the real input drain and tests: packets in
    /// the `poll_midi_input_json` shape become session events. Returns
    /// the number of decoded note messages; 0 while no recording is
    /// active (the stream then belongs to the learn panel).
    pub fn append_midi_recording_input_json(&self, packets_json: &str) -> usize {
        let packets = serde_json::from_str::<Vec<MidiRecordingPacket>>(packets_json)
            .unwrap_or_default();
        self.feed_midi_recording_packets(packets)
    }

    fn feed_midi_recording_packets(&self, packets: Vec<MidiRecordingPacket>) -> usize {
        let mut slot = match self.midi_recording_session.lock() {
            Ok(slot) => slot,
            Err(_) => return 0,
        };
        let Some(session) = slot.as_mut().filter(|session| session.active) else {
            return 0;
        };
        let mut decoded = 0usize;
        for packet in packets {
            let mut host_time = packet.host_time;
            if host_time == 0 {
                host_time = self.midi_host_time_now();
                if host_time == 0 {
                    host_time = session.start_host_time;
                }
            }
            // A zero origin (no live host clock) or a timestamp before
            // the origin can only be the synthetic/test feed: adopt it
            // as the origin and use nanosecond elapsed math. The
            // last-host-time floor resets with the origin: it was seeded
            // from the live clock at start, which on hosts with a real
            // monotonic clock (Linux) sits far above a synthetic feed's
            // timestamps and would otherwise inflate the stop elapsed
            // by the host uptime.
            if session.start_host_time == 0 || host_time < session.start_host_time {
                session.start_host_time = host_time;
                session.last_host_time = host_time;
                session.last_elapsed_samples = 0;
                session.synthetic_host_time = true;
            }
            let elapsed = session.elapsed_samples(self, host_time);
            let sample = session.start_sample.saturating_add(elapsed);
            // A pass-boundary crossing closes every still-open note at
            // its pass end before this packet's messages run, so a held
            // note never bleeds across the wrap into the next pass.
            let previous_sample =
                session.start_sample.saturating_add(session.last_elapsed_samples);
            if session.pass_index_of(sample) > session.pass_index_of(previous_sample) {
                session.finish_open_notes(sample);
            }
            // Punch-out auto-stops only without a cycle: with cycling the
            // take keeps wrapping every pass until transport stop.
            if session.cycle_range.is_none()
                && session.punch_out.is_some_and(|punch_out| sample >= punch_out)
            {
                session.auto_stop_requested = true;
            }
            let mapped_sample = session.mapped_position(sample);
            let messages = {
                let running_status = session
                    .running_status
                    .entry(packet.source_unique_id)
                    .or_default();
                decode_midi_recording_messages(&packet.data_hex, running_status)
            };
            // Only note-decoding packets advance the session's
            // last-host-time floor: clock/keep-alive packets carry no
            // recording material, and on a shared host queue a foreign
            // real-clock packet drained at stop must not stretch a
            // synthetic session's elapsed time by the host uptime.
            if !messages.is_empty() {
                session.last_host_time = session.last_host_time.max(host_time);
                session.last_elapsed_samples = elapsed;
            }
            for message in messages {
                decoded += 1;
                match message {
                    MidiRecordingMessage::NoteOn {
                        channel,
                        pitch,
                        velocity,
                    } => {
                        // Punch is judged in folded coordinates, so the
                        // window applies inside every cycle pass; without
                        // a cycle the folded position is the absolute one.
                        if session.punch_in.is_some_and(|punch_in| mapped_sample < punch_in)
                            || session
                                .punch_out
                                .is_some_and(|punch_out| mapped_sample >= punch_out)
                        {
                            continue;
                        }
                        if velocity == 0 {
                            session.end_note(
                                packet.source_unique_id,
                                channel,
                                pitch,
                                sample,
                            );
                            continue;
                        }
                        let pass_index = session.pass_index_of(sample);
                        let queue = session
                            .open_notes
                            .entry((packet.source_unique_id, channel, pitch))
                            .or_default();
                        if queue.len() < 64 {
                            queue.push_back(MidiRecordingOpenNote {
                                mapped_start_sample: mapped_sample,
                                pass_index,
                                velocity,
                            });
                        }
                    }
                    MidiRecordingMessage::NoteOff { channel, pitch } => {
                        session.end_note(packet.source_unique_id, channel, pitch, sample);
                    }
                }
            }
        }
        decoded
    }

    /// Drains the shared CoreMIDI input queue into the active MIDI
    /// recording session and returns the decoded note count. While a
    /// recording is active this owns the drain (see the session type
    /// docs); while inactive it drains nothing.
    pub fn poll_midi_recording(&self) -> usize {
        if !self.midi_recording_active() {
            return 0;
        }
        let packets_json = self.poll_midi_input_json();
        self.append_midi_recording_input_json(&packets_json)
    }

    pub fn midi_recording_active(&self) -> bool {
        self.midi_recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.active))
            .unwrap_or(false)
    }

    pub fn midi_recording_auto_stop_requested(&self) -> bool {
        self.midi_recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.auto_stop_requested))
            .unwrap_or(false)
    }

    pub fn midi_recording_track_ids(&self) -> Vec<u32> {
        self.midi_recording_session
            .lock()
            .ok()
            .and_then(|slot| {
                slot.as_ref()
                    .map(|session| session.track_ids.clone())
            })
            .unwrap_or_default()
    }

    /// Notes committed by the most recent stopped MIDI recording
    /// (0 after a discard or an empty capture).
    pub fn midi_recording_last_committed_notes(&self) -> usize {
        self.midi_recording_session
            .lock()
            .ok()
            .and_then(|slot| {
                slot.as_ref()
                    .map(|session| session.last_committed_notes)
            })
            .unwrap_or(0)
    }

    /// Unwrapped pass index per note of the most recent committed
    /// MIDI recording, in captured (completion) order — the per-pass
    /// partition of the folded take, retained for the future MIDI
    /// comp registration point. Empty after a discard, an empty
    /// capture, or before any commit.
    pub(crate) fn midi_recording_last_committed_note_passes(&self) -> Vec<u64> {
        self.midi_recording_session
            .lock()
            .ok()
            .and_then(|slot| {
                slot.as_ref()
                    .map(|session| session.last_committed_note_passes.clone())
            })
            .unwrap_or_default()
    }

    /// Completed notes captured so far in the active (or last) session.
    pub fn midi_recording_captured_notes(&self) -> usize {
        self.midi_recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.notes.len()))
            .unwrap_or(0)
    }
}

impl HirariCore {
    /// The engine block state behind this core, for live-MIDI enqueue.
    fn live_audition_block(&self) -> *mut std::ffi::c_void {
        self.engine_opt()
            .map_or(std::ptr::null_mut(), |engine| crate::get_unified_engine(engine).block())
    }

    /// Whether `track_id` may audition live input right now: the
    /// track must exist, be MIDI/Instrument, and be neither locked
    /// nor frozen, and its stored input-monitor mode must admit it
    /// (`TrackRuntime::input_monitor_audible_at`: In always, Off
    /// never, Auto only while record-armed or a recording/reserved
    /// capture is running). A track with no readable monitor mode is
    /// refused rather than guessed audible.
    fn live_audition_audible(&self, track_id: u32) -> bool {
        let Some((track_type, locked, frozen, armed)) =
            self.midi_recording_layout_track(track_id)
        else {
            return false;
        };
        if !matches!(track_type.as_str(), "Midi" | "MIDI" | "Instrument") || locked || frozen {
            return false;
        }
        let Some(mode) = self.track_input_monitor_mode(track_id) else {
            return false;
        };
        let recording = self.recording_preview_active() || self.midi_recording_active();
        crate::track_runtime::TrackRuntime::input_monitor_audible_at(mode, armed, recording)
    }

    /// Enqueues one raw channel-voice message for live audition,
    /// gated by the track's input-monitor mode (see
    /// `live_audition_audible`). A refusal is logged and enqueues
    /// nothing. The engine queue validates the message again.
    pub fn enqueue_live_midi_audition(&self, track_id: u32, data: &[u8]) -> bool {
        if !self.live_audition_audible(track_id) {
            log::debug!(
                "live MIDI audition refused for track {track_id}: input monitor does not admit it"
            );
            return false;
        }
        self.enqueue_live_midi_unchecked(track_id, data)
    }

    /// Enqueues without the monitor gate. For the feed below (which
    /// checks the gate once per batch) and for release messages.
    fn enqueue_live_midi_unchecked(&self, track_id: u32, data: &[u8]) -> bool {
        let block = self.live_audition_block();
        if block.is_null() || data.is_empty() || data.len() > 3 {
            return false;
        }
        unsafe {
            crate::engine_block_host::hirari_engine_block_enqueue_live_midi(
                block,
                track_id,
                data.as_ptr(),
                data.len() as u32,
            ) != 0
        }
    }

    /// All-notes-off for live audition: enqueues CC 123 on channel 1
    /// (`B0 7B 00`). The engine drain expands it through the
    /// articulation all-notes-off (CC 123 every channel plus a
    /// note-off per held key), so a track switch or transport stop
    /// releases held live notes even when the track's monitor mode
    /// has since changed — this release path is deliberately not
    /// monitor-gated.
    pub fn enqueue_live_midi_all_notes_off(&self, track_id: u32) -> bool {
        self.enqueue_live_midi_unchecked(track_id, &[0xb0, 123, 0])
    }

    /// Feeds one `poll_midi_input_json` batch to live audition on
    /// `track_id`: every channel-voice message (notes, pitchbend,
    /// CC, aftertouch, program) is enqueued in packet order. Returns
    /// the enqueued count; 0 when the monitor mode refuses the track
    /// (the batch is still consumed by the caller's drain — that is
    /// the point of the single-drainer arbitration) or when no
    /// packets decode. Running status is kept across calls per
    /// source (see `LIVE_AUDITION_RUNNING_STATUS`).
    pub fn feed_live_midi_audition_json(&self, packets_json: &str, track_id: u32) -> usize {
        if !self.live_audition_audible(track_id) {
            log::debug!(
                "live MIDI audition refused for track {track_id}: input monitor does not admit it"
            );
            return 0;
        }
        let packets = serde_json::from_str::<Vec<MidiRecordingPacket>>(packets_json)
            .unwrap_or_default();
        let core_key = self as *const HirariCore as usize;
        let mut enqueued = 0usize;
        for packet in packets {
            let messages = LIVE_AUDITION_RUNNING_STATUS.with(|statuses| {
                let mut statuses = statuses.borrow_mut();
                let running = statuses.entry((core_key, packet.source_unique_id)).or_default();
                decode_live_audition_messages(&packet.data_hex, running)
            });
            for message in messages {
                if self.enqueue_live_midi_unchecked(track_id, &message.data[..message.len as usize])
                {
                    enqueued += 1;
                }
            }
        }
        enqueued
    }

    /// Live audition messages queued in the engine for the next block.
    pub fn live_midi_audition_pending(&self) -> u32 {
        let block = self.live_audition_block();
        if block.is_null() {
            return 0;
        }
        unsafe { crate::engine_block_host::hirari_engine_block_live_midi_pending(block) }
    }

    /// Live audition messages evicted by the engine queue's cap.
    pub fn live_midi_audition_dropped(&self) -> u64 {
        let block = self.live_audition_block();
        if block.is_null() {
            return 0;
        }
        unsafe { crate::engine_block_host::hirari_engine_block_live_midi_dropped(block) }
    }
}

impl HirariCore {
    fn stop_midi_recording_inner(
        &self,
        commit: bool,
    ) -> Result<(usize, Vec<u32>), (&'static str, String)> {
        self.stop_midi_recording_inner_quantized(commit, None)
            .map(|(committed, track_ids, _, _)| (committed, track_ids))
    }

    /// Stop with optional input quantize: `quantize` is
    /// `(grid_beats, strength)` in the piano-roll Q button's units.
    /// Invalid parameters are refused before the take is consumed, so
    /// the session stays active and the caller can retry unquantized.
    /// Valid parameters move the captured starts on the local take
    /// (see [`quantize_midi_recording_notes`]) before the one commit
    /// transaction — quantized takes are still a single undo step.
    /// Returns `(committed_notes, track_ids, quantized, passes)` where
    /// `passes` is the number of cycle passes elapsed (1 without a
    /// cycle); every pass lands in the same single commit transaction.
    fn stop_midi_recording_inner_quantized(
        &self,
        commit: bool,
        quantize: Option<(f32, f32)>,
    ) -> Result<(usize, Vec<u32>, bool, u64), (&'static str, String)> {
        let grid_quantize = match quantize {
            Some((grid_beats, strength)) if commit => {
                let invalid = || {
                    (
                        "midi_recording_quantize_invalid",
                        "MIDI input quantize needs a positive grid and strength in (0, 1]"
                            .to_owned(),
                    )
                };
                if !grid_beats.is_finite()
                    || grid_beats <= 0.0
                    || !strength.is_finite()
                    || strength <= 0.0
                    || strength > 1.0
                {
                    return Err(invalid());
                }
                let grid_samples = self.beats_to_samples(f64::from(grid_beats));
                if grid_samples == 0 {
                    return Err(invalid());
                }
                Some((grid_samples, strength))
            }
            _ => None,
        };
        // Capture whatever is still queued so the final notes played
        // before stop are not stranded in the host queue.
        self.poll_midi_recording();
        let (mut notes, note_passes, track_ids, passes) = {
            let mut slot = self.midi_recording_session.lock().map_err(|_| {
                (
                    "midi_recording_unavailable",
                    "MIDI recording session lock is poisoned".to_owned(),
                )
            })?;
            let Some(session) = slot.as_mut() else {
                return Err((
                    "midi_recording_inactive",
                    "No MIDI recording is active".to_owned(),
                ));
            };
            if !session.active {
                return Err((
                    "midi_recording_inactive",
                    "No MIDI recording is active".to_owned(),
                ));
            }
            session.active = false;
            session.auto_stop_requested = false;
            let stop_host_time = if session.synthetic_host_time {
                session.last_host_time
            } else {
                let now = self.midi_host_time_now();
                if now > 0 {
                    now
                } else {
                    session.last_host_time
                }
            };
            // A synthetic session stops at its last fed note packet's
            // elapsed time, not a recomputation from the raw host-time
            // floor: the floor can carry the live-clock seed (or a
            // foreign real-clock packet drained by the stop poll above)
            // far beyond the synthetic timeline.
            let stop_elapsed = if session.synthetic_host_time {
                session.last_elapsed_samples
            } else {
                session.elapsed_samples(self, stop_host_time)
            };
            let stop_absolute = session.start_sample.saturating_add(stop_elapsed);
            let passes = session.passes_elapsed_at(stop_absolute);
            session.finish_open_notes(stop_absolute);
            session.last_committed_notes = 0;
            session.last_committed_note_passes.clear();
            (
                std::mem::take(&mut session.notes),
                std::mem::take(&mut session.note_passes),
                session.track_ids.clone(),
                passes,
            )
        };
        if !commit || notes.is_empty() {
            return Ok((0, track_ids, false, passes));
        }
        if notes.iter().any(|note| note.validate().is_err()) {
            return Err((
                "midi_recording_notes_invalid",
                "Captured MIDI notes failed validation".to_owned(),
            ));
        }
        // Input quantize moves the local take before the single
        // commit transaction below, so the quantized take lands in
        // the same one undo step as an unquantized one.
        let quantized = match grid_quantize {
            Some((grid_samples, strength)) => {
                if !quantize_midi_recording_notes(&mut notes, grid_samples, strength) {
                    return Err((
                        "midi_recording_quantize_invalid",
                        "Captured MIDI notes could not be quantized".to_owned(),
                    ));
                }
                true
            }
            None => false,
        };
        for &track_id in &track_ids {
            let Some((track_type, locked, frozen, _record_armed)) =
                self.midi_recording_layout_track(track_id)
            else {
                return Err((
                    "midi_recording_track_changed",
                    format!("MIDI recording track {track_id} no longer exists"),
                ));
            };
            if !matches!(track_type.as_str(), "Midi" | "MIDI" | "Instrument") || locked || frozen
            {
                return Err((
                    "midi_recording_track_changed",
                    format!("MIDI recording track {track_id} changed during recording"),
                ));
            }
        }
        let committed = notes.len();
        // Index-aligned by construction (`push_completed` pushes both
        // vecs together; quantize above only moves starts). This is
        // the per-pass partition the MIDI lane-take registration
        // consumes here, before the folded publish below (batch 420):
        // multi-pass commits stamp each note with its pass's take id;
        // the takes themselves register after the commit lands.
        debug_assert_eq!(notes.len(), note_passes.len());
        let lane_plan = self.plan_midi_lane_takes(&notes, &note_passes);
        if let Some((_, mapping)) = &lane_plan {
            for (note, pass) in notes.iter_mut().zip(note_passes.iter()) {
                if let Some(take_id) = mapping.get(&(note.track_id, *pass)) {
                    note.take_id = *take_id;
                }
            }
        }
        // One undo step for the whole take, mirroring the
        // retrospective-insert commit: explicit transaction around a
        // single contract mutation.
        self.begin_undo_transaction("Record MIDI");
        let applied = self.mutate_midi_note_contracts(true, |existing| {
            existing.extend(notes.iter().cloned());
            true
        });
        if !applied {
            let _ = self.abort_undo_transaction();
            return Err((
                "midi_recording_commit_rejected",
                "MIDI recording notes were rejected".to_owned(),
            ));
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return Err((
                "midi_recording_commit_rejected",
                "MIDI recording undo commit failed".to_owned(),
            ));
        }
        // Lane takes register after the commit lands (batch 420):
        // at the new native depth their comping-history entry bundles
        // with this recording's undo step, so one undo removes the
        // notes and their takes together. Registration failure only
        // warns — the notes stay committed (tagged with unregistered
        // ids, which the future comp filter treats as untagged).
        if let Some((takes, _)) = &lane_plan {
            if !self.register_midi_lane_takes(takes) {
                log::warn!(
                    "MIDI lane takes for committed cycle recording could not be registered; \
                     notes keep their take tags without registry entries"
                );
            }
        }
        if let Ok(mut slot) = self.midi_recording_session.lock() {
            if let Some(session) = slot.as_mut() {
                session.last_committed_notes = committed;
                session.last_committed_note_passes = note_passes;
            }
        }
        Ok((committed, track_ids, quantized, passes))
    }

    /// Stops the active MIDI recording. With `commit` the captured
    /// notes land on the armed track(s) as one undo step; an empty
    /// capture is a no-op success with no undo entry. Without
    /// `commit` the capture is discarded.
    pub fn stop_midi_recording(&self, commit: bool) -> bool {
        self.stop_midi_recording_inner(commit).is_ok()
    }

    /// Stops the active MIDI recording, quantizing the captured
    /// starts to `grid_beats` at `strength` (0, 1] inside the same
    /// single commit/undo step when `commit` is set. Invalid
    /// quantize parameters refuse before the take is consumed.
    pub fn stop_midi_recording_quantized(
        &self,
        commit: bool,
        grid_beats: f32,
        strength: f32,
    ) -> bool {
        self.stop_midi_recording_inner_quantized(commit, Some((grid_beats, strength)))
            .is_ok()
    }

    pub fn stop_midi_recording_quantized_diagnostic_json(
        &self,
        commit: bool,
        grid_beats: f32,
        strength: f32,
    ) -> String {
        match self.stop_midi_recording_inner_quantized(commit, Some((grid_beats, strength))) {
            Ok((committed_notes, track_ids, quantized, passes)) => serde_json::json!({
                "ok": true,
                "operation": "stop_midi_recording",
                "committed_notes": committed_notes,
                "discarded": !commit,
                "quantized": quantized,
                "passes": passes,
                "track_ids": track_ids,
            })
            .to_string(),
            Err((code, message)) => serde_json::json!({
                "ok": false,
                "code": code,
                "message": message,
                "retryable": false,
                "committed_notes": 0,
            })
            .to_string(),
        }
    }

    pub fn stop_midi_recording_diagnostic_json(&self, commit: bool) -> String {
        match self.stop_midi_recording_inner_quantized(commit, None) {
            Ok((committed_notes, track_ids, quantized, passes)) => serde_json::json!({
                "ok": true,
                "operation": "stop_midi_recording",
                "committed_notes": committed_notes,
                "discarded": !commit,
                "quantized": quantized,
                "passes": passes,
                "track_ids": track_ids,
            })
            .to_string(),
            Err((code, message)) => serde_json::json!({
                "ok": false,
                "code": code,
                "message": message,
                "retryable": false,
                "committed_notes": 0,
            })
            .to_string(),
        }
    }
}

#[cfg(test)]
mod recording_prepared_import_tests {
    use super::*;

    // `finish_prepared_recording` (via `keep_recovered_recording`) consumes
    // the prepared path with `take()` on a successful import, leaving
    // `path: None` behind. Re-importing that consumed value used to panic
    // on `expect`; it must now return an error instead. Constructing the
    // consumed state directly is the minimal fixture for that branch (the
    // native import-ticket path to status 1 is covered by the integration
    // recording workflow tests).
    #[test]
    fn punch_point_setter_validates_pair_and_diagnostic_reports() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        // A fresh core carries no punch points (legacy defaults).
        assert_eq!(core.punch_start_sample(), None);
        assert_eq!(core.punch_end_sample(), None);
        assert!(!core.is_punch_enabled());

        // An inverted or empty pair is refused without mutating state,
        // whether or not punch is being enabled.
        assert!(!core.set_punch_points(Some(9_600), Some(4_800), true));
        assert!(!core.set_punch_points(Some(4_800), Some(4_800), false));
        assert_eq!(core.punch_start_sample(), None);
        // An enabled punch needs both points.
        assert!(!core.set_punch_points(Some(4_800), None, true));
        assert!(!core.set_punch_points(None, Some(9_600), true));
        assert!(!core.is_punch_enabled());

        // A disabled punch may carry one draft point.
        assert!(core.set_punch_points(Some(4_800), None, false));
        assert_eq!(core.punch_start_sample(), Some(4_800));
        assert!(!core.is_punch_enabled());

        // The diagnostic twin reports the accepted state like the cycle one.
        let accepted: serde_json::Value = serde_json::from_str(
            &core.set_punch_points_diagnostic_json(Some(4_800), Some(9_600), true),
        )
        .unwrap();
        assert_eq!(accepted["ok"], true);
        assert_eq!(accepted["operation"], "set_punch_points");
        assert_eq!(accepted["enabled"], true);
        assert_eq!(accepted["start_sample"], 4_800);
        assert_eq!(accepted["end_sample"], 9_600);
        assert!(core.is_punch_enabled());

        let refused: serde_json::Value = serde_json::from_str(
            &core.set_punch_points_diagnostic_json(Some(9_600), Some(4_800), true),
        )
        .unwrap();
        assert_eq!(refused["ok"], false);
        assert_eq!(refused["code"], "invalid_punch_range");
        // The refusal left the accepted pair untouched.
        assert_eq!(core.punch_start_sample(), Some(4_800));
        assert_eq!(core.punch_end_sample(), Some(9_600));

        // The plain-sample twin mirrors `set_cycle_range`.
        assert!(core.set_punch_range(100, 200, false));
        assert_eq!(core.punch_start_sample(), Some(100));
        assert_eq!(core.punch_end_sample(), Some(200));
        assert!(!core.is_punch_enabled());

        // A new project clears the locators like the cycle range.
        core.new_project();
        assert_eq!(core.punch_start_sample(), None);
        assert_eq!(core.punch_end_sample(), None);
        assert!(!core.is_punch_enabled());
    }

    #[test]
    fn recording_import_prepared_without_file_returns_err_not_panic() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let prepared = PreparedRecordingRecovery {
            path: None,
            frames: 4096,
            managed_source: None,
        };
        let error = core
            .import_prepared_recording(prepared, 1)
            .expect_err("importing a consumed prepared recording must fail");
        assert!(
            error.to_string().contains("prepared recording has no file (already imported?)"),
            "unexpected error: {error}"
        );
    }
}

#[cfg(test)]
mod midi_recording_tests {
    use super::*;

    const BASE_HOST_TIME: u64 = 1_000_000_000;
    const QUARTER_SECOND_NS: u64 = 250_000_000;

    fn packet(host_time: u64, data_hex: &str) -> serde_json::Value {
        serde_json::json!({
            "source_unique_id": 7,
            "host_time": host_time,
            "data_hex": data_hex,
        })
    }

    fn feed(core: &HirariCore, packets: Vec<serde_json::Value>) -> usize {
        core.append_midi_recording_input_json(&serde_json::Value::Array(packets).to_string())
    }

    fn notes_on(core: &HirariCore, track_id: u32) -> Vec<MidiNoteContract> {
        serde_json::from_str::<Vec<MidiNoteContract>>(&core.midi_notes_json())
            .expect("MIDI notes JSON must parse")
            .into_iter()
            .filter(|note| note.track_id == track_id)
            .collect()
    }

    #[test]
    fn midi_recording_commits_notes_as_one_undo_step() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(4.0);
        core.set_playhead(start);
        let sample_rate = core.get_sample_rate();
        assert!(sample_rate > 0.0);
        let depth_before = core.undo_depth();

        assert!(core.start_midi_recording(track));
        assert!(core.midi_recording_active());
        // A second start while active is refused, not a re-origin.
        assert!(!core.start_midi_recording(track));

        // Note 60 (velocity 90) for a quarter second, then note 64
        // (velocity 70) left open to be closed at stop.
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "903c5a"),
                    packet(BASE_HOST_TIME + QUARTER_SECOND_NS, "803c00"),
                    packet(BASE_HOST_TIME + 2 * QUARTER_SECOND_NS, "904046"),
                ],
            ),
            3
        );
        assert_eq!(core.midi_recording_captured_notes(), 1);

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 2);
        assert!(!core.midi_recording_active());
        assert_eq!(core.midi_recording_last_committed_notes(), 2);
        assert_eq!(core.undo_depth(), depth_before + 1);

        let expected_quarter = (sample_rate * 0.25).round() as u64;
        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 2);
        assert_eq!(landed[0].pitch, 60);
        assert_eq!(landed[0].velocity, 90);
        assert_eq!(landed[0].start_sample, start);
        assert_eq!(landed[0].length_samples, expected_quarter);
        assert_eq!(landed[1].pitch, 64);
        assert_eq!(landed[1].velocity, 70);
        assert_eq!(landed[1].start_sample, start + 2 * expected_quarter);
        assert_eq!(landed[1].length_samples, 1);

        core.undo();
        assert!(notes_on(&core, track).is_empty(), "one undo removes the take");
        assert_eq!(core.midi_notes_json(), "[]");
    }

    #[test]
    fn midi_recording_empty_capture_is_noop_without_undo() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let depth_before = core.undo_depth();

        assert!(core.start_midi_recording(track));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 0);
        assert_eq!(core.undo_depth(), depth_before);
        assert_eq!(core.midi_notes_json(), "[]");

        // Discard path: fed notes never land and record no undo entry.
        assert!(core.start_midi_recording(track));
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "903c5a"),
                    packet(BASE_HOST_TIME + QUARTER_SECOND_NS, "803c00"),
                ],
            ),
            2
        );
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(false))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["discarded"], true);
        assert_eq!(diagnostic["committed_notes"], 0);
        assert_eq!(core.undo_depth(), depth_before);
        assert_eq!(core.midi_notes_json(), "[]");

        // Stopping with nothing active is a named refusal, not a panic.
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["code"], "midi_recording_inactive");
    }

    #[test]
    fn midi_recording_refuses_wrong_kind_missing_and_frozen_tracks() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.start_midi_recording_diagnostic_json(audio))
                .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "midi_recording_track_not_midi");
        assert!(!core.midi_recording_active());

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.start_midi_recording_diagnostic_json(999_999))
                .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["code"], "midi_recording_track_not_found");

        // Frozen is the track edit-lock the layout carries: recording
        // onto a frozen MIDI track is refused by name.
        let frozen = core.add_midi_track();
        assert_ne!(frozen, 0);
        assert!(core.freeze_track_to_project_end(frozen));
        assert!(core.is_track_frozen(frozen));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.start_midi_recording_diagnostic_json(frozen))
                .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["code"], "midi_recording_track_frozen");
        assert!(!core.midi_recording_active());
    }

    #[test]
    fn midi_recording_punch_drops_pre_punch_notes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(4.0);
        let sample_rate = core.get_sample_rate();
        let punch_in = start + (sample_rate * 0.5).round() as u64;
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_diagnostic_json(
                &[track],
                start,
                Some(punch_in),
                None,
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");

        // Note 60 entirely before the punch: dropped. Note 62 after
        // the punch: kept at its played position.
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "903c5a"),
                    packet(BASE_HOST_TIME + QUARTER_SECOND_NS, "803c00"),
                    packet(BASE_HOST_TIME + 3 * QUARTER_SECOND_NS, "903e46"),
                    packet(BASE_HOST_TIME + 4 * QUARTER_SECOND_NS, "803e00"),
                ],
            ),
            4
        );
        assert!(core.stop_midi_recording(true));
        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 1);
        assert_eq!(landed[0].pitch, 62);
        assert_eq!(
            landed[0].start_sample,
            start + (sample_rate * 0.75).round() as u64
        );
    }

    /// One off-grid take played 60ms into a 16th grid cell; returns
    /// the core plus the played (unquantized) start and grid size so
    /// each strength case asserts against the `quantize_track_midi`
    /// formula recomputed here.
    fn quantize_fixture() -> (HirariCore, u32, u64, u64, u64) {
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(4.0);
        core.set_playhead(start);
        assert!(core.start_midi_recording(track));
        let sample_rate = core.get_sample_rate();
        // A CC packet at BASE anchors the synthetic host-time origin;
        // without it the first note packet would adopt the origin and
        // the 60ms offset would collapse to zero.
        assert_eq!(feed(&core, vec![packet(BASE_HOST_TIME, "b00100")]), 0);
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME + 60_000_000, "903c5a"),
                    packet(BASE_HOST_TIME + 160_000_000, "803c00"),
                ],
            ),
            2
        );
        let played_start =
            start + (60_000_000.0 * sample_rate / 1_000_000_000.0).round() as u64;
        let grid = core.beats_to_samples(0.25);
        assert_ne!(played_start % grid, 0, "fixture note must start off-grid");
        (core, track, start, played_start, grid)
    }

    #[test]
    fn midi_recording_input_quantize_full_strength_snaps_in_one_undo() {
        let _guard = crate::tests::native_engine_test_guard();
        let (core, track, _start, played_start, grid) = quantize_fixture();
        let depth_before = core.undo_depth();
        let target = ((played_start as f64 / grid as f64).round() * grid as f64) as u64;

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.stop_midi_recording_quantized_diagnostic_json(true, 0.25, 1.0),
        )
        .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["quantized"], true);
        assert_eq!(diagnostic["committed_notes"], 1);
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "quantized commit is still one undo step"
        );

        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 1);
        assert_eq!(landed[0].start_sample, target);
        assert_eq!(landed[0].start_sample % grid, 0, "note lands on the grid");
        assert_ne!(landed[0].start_sample, played_start);
        // Quantize moves starts only; the played length is preserved.
        let sample_rate = core.get_sample_rate();
        assert_eq!(
            landed[0].length_samples,
            (100_000_000.0 * sample_rate / 1_000_000_000.0).round() as u64
        );

        core.undo();
        assert!(notes_on(&core, track).is_empty(), "one undo removes the take");
    }

    #[test]
    fn midi_recording_input_quantize_partial_strength_moves_proportionally() {
        let _guard = crate::tests::native_engine_test_guard();
        let (core, track, _start, played_start, grid) = quantize_fixture();
        let target = ((played_start as f64 / grid as f64).round() * grid as f64) as u64;
        let expected =
            (played_start as f64 + (target as f64 - played_start as f64) * 0.5).round() as u64;
        assert_ne!(expected, played_start);
        assert_ne!(expected, target);

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.stop_midi_recording_quantized_diagnostic_json(true, 0.25, 0.5),
        )
        .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["quantized"], true);

        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 1);
        assert_eq!(landed[0].start_sample, expected);
    }

    #[test]
    fn midi_recording_input_quantize_invalid_params_refuse_without_consuming() {
        let _guard = crate::tests::native_engine_test_guard();
        let (core, track, _start, played_start, _grid) = quantize_fixture();

        for (grid_beats, strength) in [(0.25f32, 1.5f32), (0.0, 1.0)] {
            let diagnostic: serde_json::Value = serde_json::from_str(
                &core.stop_midi_recording_quantized_diagnostic_json(
                    true, grid_beats, strength,
                ),
            )
            .expect("stop diagnostic must be JSON");
            assert_eq!(diagnostic["ok"], false, "diagnostic: {diagnostic}");
            assert_eq!(diagnostic["code"], "midi_recording_quantize_invalid");
            assert!(
                core.midi_recording_active(),
                "refusal must leave the take recordable"
            );
        }

        // The same take still commits unquantized afterwards.
        assert!(core.stop_midi_recording(true));
        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 1);
        assert_eq!(landed[0].start_sample, played_start);
    }

    /// Host timestamp `offset_samples` after the synthetic origin. The
    /// offsets used below are whole fractions of a second at the
    /// fixture rate, so the ns<->sample round trip is exact.
    fn host_at(core: &HirariCore, offset_samples: u64) -> u64 {
        BASE_HOST_TIME
            + (offset_samples as f64 * 1_000_000_000.0 / core.get_sample_rate()).round() as u64
    }

    /// `(cycle_start, cycle_end, one_beat_samples)` for a 4-beat cycle
    /// starting at beat 4 under the fixture's constant tempo.
    fn cycle_fixture(core: &HirariCore) -> (u64, u64, u64) {
        let cycle_start = core.beats_to_samples(4.0);
        let cycle_end = core.beats_to_samples(8.0);
        let beat = (cycle_end - cycle_start) / 4;
        assert!(beat > 0 && (cycle_end - cycle_start) % 4 == 0);
        (cycle_start, cycle_end, beat)
    }

    #[test]
    fn midi_cycle_recording_folds_two_passes_into_one_undo_step() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, beat) = cycle_fixture(&core);
        let span = cycle_end - cycle_start;
        let depth_before = core.undo_depth();

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &[track],
                cycle_start,
                None,
                None,
                Some((cycle_start, cycle_end)),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["cycle_start"], cycle_start);
        assert_eq!(diagnostic["cycle_end"], cycle_end);

        // Pass 0: note 60 (velocity 90) one beat in. Pass 1: note 62 at
        // the same folded position plus note 60 again at a different
        // velocity — the passes land folded onto one lane.
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "b00100"),
                    packet(host_at(&core, beat), "903c5a"),
                    packet(host_at(&core, 2 * beat), "803c00"),
                    packet(host_at(&core, span + beat), "903e46"),
                    packet(host_at(&core, span + 2 * beat), "803e00"),
                    packet(host_at(&core, span + beat), "903c64"),
                    packet(host_at(&core, span + 2 * beat), "803c00"),
                ],
            ),
            6
        );
        assert!(core.midi_recording_active());
        assert!(!core.midi_recording_auto_stop_requested());

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 3);
        assert_eq!(diagnostic["passes"], 2);
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "all cycle passes land in one undo step"
        );

        let mut landed = notes_on(&core, track);
        landed.sort_by_key(|note| (note.pitch, note.velocity));
        assert_eq!(landed.len(), 3);
        for note in &landed {
            assert_eq!(note.region_id, 0, "folded lane stays track-scoped");
            assert_eq!(note.start_sample, cycle_start + beat, "pass folds modulo cycle");
            assert_eq!(note.length_samples, beat);
        }
        assert_eq!(
            landed
                .iter()
                .map(|note| (note.pitch, note.velocity))
                .collect::<Vec<_>>(),
            vec![(60, 90), (60, 100), (62, 70)],
            "both passes keep their own notes at the folded position"
        );

        core.undo();
        assert!(
            notes_on(&core, track).is_empty(),
            "one undo removes every pass"
        );
    }

    #[test]
    fn midi_cycle_recording_stamps_lane_takes_and_undo_removes_them() {
        // Batch 420 foundation: a two-pass cycle commit stamps each
        // note with its pass's lane take id and registers one lane
        // take per pass; the recording's single undo removes notes
        // and takes together (comping bundles at the same depth),
        // and redo restores both. Playback is unchanged (no filter
        // yet — registration alone is inaudible by design).
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, beat) = cycle_fixture(&core);
        let span = cycle_end - cycle_start;
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &[track],
                cycle_start,
                None,
                None,
                Some((cycle_start, cycle_end)),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "b00100"),
                    packet(host_at(&core, beat), "903c5a"),
                    packet(host_at(&core, 2 * beat), "803c00"),
                    packet(host_at(&core, span + beat), "903e46"),
                    packet(host_at(&core, 2 * beat + span), "803e00"),
                    packet(host_at(&core, span + beat), "903c64"),
                    packet(host_at(&core, 2 * beat + span), "803c00"),
                ],
            ),
            6
        );
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["passes"], 2, "diagnostic: {diagnostic}");

        let comp: serde_json::Value =
            serde_json::from_str(&core.comping_snapshot_json()).unwrap();
        let takes = comp["takes"].as_array().expect("takes array");
        assert_eq!(takes.len(), 2, "one lane take per pass: {takes:?}");
        assert!(takes.iter().all(|take| take["lane"] == true));
        assert!(takes
            .iter()
            .all(|take| take["regions"][0]["region_id"] == 0
                && take["regions"][0]["track_id"] == track as u64));
        assert!(
            comp["current_comp"].as_array().is_some_and(|s| s.is_empty()),
            "foundation registers takes only — no segments yet: {comp}"
        );

        let mut landed = notes_on(&core, track);
        landed.sort_by_key(|note| (note.pitch, note.velocity));
        assert_eq!(landed.len(), 3);
        let pass0_take = landed
            .iter()
            .find(|note| note.pitch == 60 && note.velocity == 90)
            .expect("pass-0 note")
            .take_id;
        let pass1_notes: Vec<u32> = landed
            .iter()
            .filter(|note| (note.pitch == 62 && note.velocity == 70)
                || (note.pitch == 60 && note.velocity == 100))
            .map(|note| note.take_id)
            .collect();
        assert_ne!(pass0_take, 0, "pass-0 note must be tagged");
        assert!(
            pass1_notes.iter().all(|id| *id != 0 && *id != pass0_take),
            "pass-1 notes share one distinct take id: {pass1_notes:?}"
        );
        assert_eq!(
            takes
                .iter()
                .map(|take| take["id"].as_u64().unwrap() as u32)
                .collect::<std::collections::HashSet<_>>(),
            std::collections::HashSet::from([pass0_take, pass1_notes[0]]),
            "registry ids match the note tags"
        );

        core.undo();
        assert!(notes_on(&core, track).is_empty(), "undo removes the notes");
        let comp: serde_json::Value =
            serde_json::from_str(&core.comping_snapshot_json()).unwrap();
        assert_eq!(
            comp["takes"].as_array().unwrap().len(),
            0,
            "one undo removes the lane takes with the recording: {comp}"
        );

        core.redo();
        assert_eq!(notes_on(&core, track).len(), 3, "redo restores the notes");
        let comp: serde_json::Value =
            serde_json::from_str(&core.comping_snapshot_json()).unwrap();
        assert_eq!(
            comp["takes"].as_array().unwrap().len(),
            2,
            "redo restores the lane takes: {comp}"
        );
    }


    #[test]
    fn midi_comp_filter_mutes_other_passes_after_take_selection() {
        // Batch 421 step 2: with no lane segments every pass plays
        // (folded behavior). Selecting a lane take segments its span;
        // the next publish then schedules only that pass's notes,
        // while authoring metadata keeps every note.
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, beat) = cycle_fixture(&core);
        let span = cycle_end - cycle_start;
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &[track],
                cycle_start,
                None,
                None,
                Some((cycle_start, cycle_end)),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "b00100"),
                    packet(host_at(&core, beat), "903c5a"),
                    packet(host_at(&core, 2 * beat), "803c00"),
                    packet(host_at(&core, span + beat), "903e46"),
                    packet(host_at(&core, 2 * beat + span), "803e00"),
                    packet(host_at(&core, span + beat), "903c64"),
                    packet(host_at(&core, 2 * beat + span), "803c00"),
                ],
            ),
            6
        );
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["passes"], 2, "diagnostic: {diagnostic}");

        let audible_count = |core: &HirariCore| core.midi_notes_snapshot().len() / 10;
        assert_eq!(audible_count(&core), 3, "no segments yet: every pass plays");

        let landed = notes_on(&core, track);
        let pass0_take = landed
            .iter()
            .find(|note| note.pitch == 60 && note.velocity == 90)
            .expect("pass-0 note")
            .take_id;
        let pass1_take = landed
            .iter()
            .find(|note| note.pitch == 62)
            .expect("pass-1 note")
            .take_id;
        assert_ne!(pass0_take, 0);
        assert_ne!(pass1_take, pass0_take);

        // Select pass 1 (creates the full-span segment), republish.
        assert!(core.select_comp_take(pass1_take));
        assert!(core.replace_midi_note_contracts(notes_on(&core, track), false));
        assert_eq!(audible_count(&core), 2, "only pass-1 notes schedule");
        assert_eq!(
            notes_on(&core, track).len(),
            3,
            "authoring metadata keeps every pass"
        );

        // Select pass 0 instead: republish flips the audible set.
        assert!(core.select_comp_take(pass0_take));
        assert!(core.replace_midi_note_contracts(notes_on(&core, track), false));
        assert_eq!(audible_count(&core), 1, "only the pass-0 note schedules");

        // Pure helper table (same rules, no engine round-trip).
        let comp: crate::comping::CompingOrchestrator = serde_json::from_str(
            &core.comping_snapshot_json(),
        )
        .expect("comp snapshot parses");
        let note = |take_id: u32, region_id: u32, start: u64| {
            let mut n = notes_on(&core, track)[0].clone();
            n.take_id = take_id;
            n.region_id = region_id;
            n.start_sample = start;
            n
        };
        let at = cycle_start + beat;
        assert!(super::midi_note_audible_under_comp(&note(0, 0, at), &comp), "untagged plays");
        assert!(!super::midi_note_audible_under_comp(&note(pass1_take, 0, at), &comp), "other pass muted");
        assert!(super::midi_note_audible_under_comp(&note(pass0_take, 0, at), &comp), "selected pass plays");
        assert!(
            super::midi_note_audible_under_comp(&note(pass1_take, 5, at), &comp),
            "region-owned notes are never lane-filtered"
        );
        assert!(
            super::midi_note_audible_under_comp(&note(pass1_take, 0, at + span + 1_000), &comp),
            "outside every lane segment: plays"
        );
    }

    #[test]
    fn midi_cycle_pass_buckets_partition_completed_notes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, beat) = cycle_fixture(&core);
        let span = cycle_end - cycle_start;
        let depth_before = core.undo_depth();

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &[track],
                cycle_start,
                None,
                None,
                Some((cycle_start, cycle_end)),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");

        // Pass 0: note 60. Pass 1: note 62, then note 60 at another
        // velocity (the existing two-pass fixture's shape).
        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "b00100"),
                    packet(host_at(&core, beat), "903c5a"),
                    packet(host_at(&core, 2 * beat), "803c00"),
                    packet(host_at(&core, span + beat), "903e46"),
                    packet(host_at(&core, span + 2 * beat), "803e00"),
                    packet(host_at(&core, span + beat), "903c64"),
                    packet(host_at(&core, span + 2 * beat), "803c00"),
                ],
            ),
            6
        );

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 3);
        assert_eq!(diagnostic["passes"], 2);
        assert_eq!(core.undo_depth(), depth_before + 1);

        // The retained buckets partition the folded commit by pass in
        // completion order, index-aligned with the committed notes.
        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 3);
        let note_passes = core.midi_recording_last_committed_note_passes();
        assert_eq!(note_passes, vec![0, 1, 1]);
        assert_eq!(note_passes.len(), core.midi_recording_last_committed_notes());

        core.undo();
        assert!(notes_on(&core, track).is_empty(), "one undo removes every pass");
    }

    #[test]
    fn midi_cycle_two_passes_register_lane_takes_without_segments_or_playback_effect() {
        // Blocker-map pin (see the session docs): until note-level
        // comp filtering exists, a two-pass MIDI cycle commit must
        // leave the comp registry untouched — no take, no segment
        // playback would ignore — and the folded lane stays the one
        // undo step it is today.
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, beat) = cycle_fixture(&core);
        let span = cycle_end - cycle_start;
        let depth_before = core.undo_depth();
        let comping_before: crate::comping::CompingOrchestrator =
            serde_json::from_str(&core.comping_snapshot_json()).expect("comping snapshot");

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &[track],
                cycle_start,
                None,
                None,
                Some((cycle_start, cycle_end)),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");

        assert_eq!(
            feed(
                &core,
                vec![
                    packet(BASE_HOST_TIME, "b00100"),
                    packet(host_at(&core, beat), "903c5a"),
                    packet(host_at(&core, 2 * beat), "803c00"),
                    packet(host_at(&core, span + beat), "903e46"),
                    packet(host_at(&core, span + 2 * beat), "803e00"),
                ],
            ),
            4
        );

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 2);
        assert_eq!(diagnostic["passes"], 2);
        assert_eq!(core.undo_depth(), depth_before + 1);

        // Folded lane unchanged. Batch 420 foundation: the two
        // passes DO register lane takes now (tagged notes), but with
        // no segments — so no active take resolves anywhere in the
        // cycle span and playback is unchanged (no fake comp: the
        // note filter is the remaining increment).
        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 2);
        for note in &landed {
            assert_eq!(note.region_id, 0, "folded lane stays track-scoped");
            assert_eq!(note.start_sample, cycle_start + beat);
        }
        assert_ne!(landed[0].take_id, landed[1].take_id, "pass tags differ");
        let comping_after: crate::comping::CompingOrchestrator =
            serde_json::from_str(&core.comping_snapshot_json()).expect("comping snapshot");
        assert_eq!(comping_after.takes.len(), 2, "one lane take per pass");
        assert!(
            comping_after.takes.iter().all(|take| take.lane
                && take.regions.len() == 1
                && take.regions[0].region_id == 0
                && take.regions[0].track_id == track),
            "lane takes bind the track lane only: {:?}",
            comping_after.takes
        );
        assert!(
            comping_after.current_comp.is_empty(),
            "foundation registers takes only — no segments, no fake comp"
        );
        assert_eq!(core.resolve_comp_at(cycle_start + beat), (0, 0));

        core.undo();
        assert!(notes_on(&core, track).is_empty(), "one undo removes every pass");
        let comping_undone: crate::comping::CompingOrchestrator =
            serde_json::from_str(&core.comping_snapshot_json()).expect("comping snapshot");
        assert_eq!(comping_undone, comping_before);
    }

    #[test]
    fn midi_cycle_punch_drops_pre_punch_notes_on_every_pass() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, beat) = cycle_fixture(&core);
        let span = cycle_end - cycle_start;
        let half = beat / 2;
        let depth_before = core.undo_depth();

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &[track],
                cycle_start,
                Some(cycle_start + beat),
                Some(cycle_start + 3 * beat),
                Some((cycle_start, cycle_end)),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");

        // Each pass plays: note 60 entirely before punch-in (dropped),
        // note 62 inside the punch window (kept), note 64 after
        // punch-out (dropped). Feed pass 0 first and confirm punch-out
        // did NOT auto-stop the cycling take.
        let mut packets = vec![packet(BASE_HOST_TIME, "b00100")];
        for pass in [0u64, span] {
            packets.extend([
                packet(host_at(&core, pass), "903c5a"),
                packet(host_at(&core, pass + half), "803c00"),
                packet(host_at(&core, pass + 2 * beat), "903e46"),
                packet(host_at(&core, pass + 2 * beat + half), "803e00"),
                packet(host_at(&core, pass + 3 * beat + half), "90405a"),
                packet(host_at(&core, pass + 3 * beat + half + half), "804000"),
            ]);
            feed(&core, packets.clone());
            packets.clear();
            assert!(
                core.midi_recording_active(),
                "cycle+punch keeps cycling past punch-out"
            );
            assert!(
                !core.midi_recording_auto_stop_requested(),
                "punch-out must not auto-stop a cycling take"
            );
        }

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 2);
        assert_eq!(diagnostic["passes"], 2);
        assert_eq!(core.undo_depth(), depth_before + 1);

        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 2, "only the in-punch note of each pass lands");
        for note in &landed {
            assert_eq!(note.pitch, 62);
            assert_eq!(note.start_sample, cycle_start + 2 * beat);
            assert_eq!(note.length_samples, half);
        }

        core.undo();
        assert!(notes_on(&core, track).is_empty(), "one undo removes every pass");
    }

    #[test]
    fn midi_cycle_open_note_closes_at_pass_end() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, beat) = cycle_fixture(&core);
        let span = cycle_end - cycle_start;

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &[track],
                cycle_start,
                None,
                None,
                Some((cycle_start, cycle_end)),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");

        // Note-on one beat before the cycle end, note-off one beat into
        // the next pass: the note must close at the pass end, not bleed
        // across the wrap.
        feed(
            &core,
            vec![
                packet(BASE_HOST_TIME, "b00100"),
                packet(host_at(&core, span - beat), "903c5a"),
                packet(host_at(&core, span + beat), "803c00"),
            ],
        );
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["committed_notes"], 1);
        assert_eq!(diagnostic["passes"], 2);

        let landed = notes_on(&core, track);
        assert_eq!(landed.len(), 1);
        assert_eq!(landed[0].pitch, 60);
        assert_eq!(landed[0].start_sample, cycle_end - beat);
        assert_eq!(
            landed[0].length_samples, beat,
            "held note closes at the pass end (cycle end)"
        );
    }

    #[test]
    fn midi_cycle_empty_capture_is_noop_without_undo() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, cycle_end, _beat) = cycle_fixture(&core);
        let depth_before = core.undo_depth();

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &[track],
                cycle_start,
                None,
                None,
                Some((cycle_start, cycle_end)),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.stop_midi_recording_diagnostic_json(true))
                .expect("stop diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["committed_notes"], 0);
        assert_eq!(diagnostic["passes"], 1);
        assert_eq!(core.undo_depth(), depth_before);
        assert_eq!(core.midi_notes_json(), "[]");
    }

    #[test]
    fn midi_punch_out_without_cycle_still_auto_stops() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let (cycle_start, _cycle_end, beat) = cycle_fixture(&core);

        // The legacy tracks entry (no cycle): punch-out auto-stop is
        // unchanged from the single-pass behavior.
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.start_midi_recording_tracks_diagnostic_json(
                &[track],
                cycle_start,
                None,
                Some(cycle_start + 2 * beat),
            ),
        )
        .expect("start diagnostic must be JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert!(diagnostic.get("cycle_start").is_none());

        feed(
            &core,
            vec![
                packet(BASE_HOST_TIME, "b00100"),
                packet(host_at(&core, beat), "903c5a"),
                packet(host_at(&core, 3 * beat), "b00100"),
            ],
        );
        assert!(core.midi_recording_auto_stop_requested());
        assert!(core.stop_midi_recording(true));
    }

    #[test]
    fn live_audition_monitor_gating_auto_in_off() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let note_on = [0x90, 60, 90];

        // Auto (the engine default) with the track neither armed nor
        // recording: refused, nothing queued.
        assert_eq!(core.track_input_monitor_mode(track), Some(0));
        assert!(!core.enqueue_live_midi_audition(track, &note_on));
        assert_eq!(core.live_midi_audition_pending(), 0);

        // Auto + armed: admitted.
        assert!(core.set_track_armed(track, true));
        assert!(core.enqueue_live_midi_audition(track, &note_on));
        assert_eq!(core.live_midi_audition_pending(), 1);

        // Off refuses even while armed; In admits even while unarmed.
        assert!(core.set_track_input_monitor_mode(track, 2));
        assert!(!core.enqueue_live_midi_audition(track, &note_on));
        assert_eq!(core.live_midi_audition_pending(), 1);
        assert!(core.set_track_armed(track, false));
        assert!(core.set_track_input_monitor_mode(track, 1));
        assert!(core.enqueue_live_midi_audition(track, &note_on));
        assert_eq!(core.live_midi_audition_pending(), 2);

        // A non-MIDI track and a missing track never audition.
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        assert!(!core.enqueue_live_midi_audition(audio, &note_on));
        assert!(!core.enqueue_live_midi_audition(999_999, &note_on));
        assert_eq!(core.live_midi_audition_pending(), 2);
    }

    #[test]
    fn live_audition_feed_decodes_notes_cc_and_pitchbend() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        assert!(core.set_track_input_monitor_mode(track, 1));

        // Note-on, CC 1, pitchbend, note-off, and a running-status
        // second note-on in one packet (explicit status first).
        let packets = serde_json::json!([
            {"source_unique_id": 9, "host_time": BASE_HOST_TIME, "data_hex": "903c5a"},
            {"source_unique_id": 9, "host_time": BASE_HOST_TIME, "data_hex": "b10140"},
            {"source_unique_id": 9, "host_time": BASE_HOST_TIME, "data_hex": "e00040"},
            {"source_unique_id": 9, "host_time": BASE_HOST_TIME, "data_hex": "803c00"},
            {"source_unique_id": 9, "host_time": BASE_HOST_TIME, "data_hex": "903c5a3e46"},
        ])
        .to_string();
        assert_eq!(core.feed_live_midi_audition_json(&packets, track), 6);
        assert_eq!(core.live_midi_audition_pending(), 6);

        // Malformed wire bytes never reach the queue.
        assert!(!core.enqueue_live_midi_audition(track, &[0x90, 60]));
        assert!(!core.enqueue_live_midi_audition(track, &[0xf8, 0, 0]));
        assert!(!core.enqueue_live_midi_audition(track, &[0x90, 200, 90]));
        assert_eq!(core.live_midi_audition_pending(), 6);
    }

    #[test]
    fn live_audition_all_notes_off_bypasses_monitor_gate() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        // Off silences notes but a release must still land, so a held
        // note cannot stick when the monitor flips off mid-note.
        assert!(core.set_track_input_monitor_mode(track, 2));
        assert!(!core.enqueue_live_midi_audition(track, &[0x90, 60, 90]));
        assert!(core.enqueue_live_midi_all_notes_off(track));
        assert_eq!(core.live_midi_audition_pending(), 1);
    }
}
