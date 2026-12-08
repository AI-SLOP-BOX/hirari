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
