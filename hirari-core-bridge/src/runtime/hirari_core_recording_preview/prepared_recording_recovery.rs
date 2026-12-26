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
