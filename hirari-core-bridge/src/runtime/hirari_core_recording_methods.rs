/// One pull of driver input into the recording session, shared by the
/// timer path and the dedicated poll worker. After a queue drop the
/// worker fails the capture instead of faking contiguity.
fn recorder_poll_once(
    session: &std::sync::Arc<std::sync::Mutex<Option<recording_session::RecordingSession>>>,
    driver_handle: usize,
) -> anyhow::Result<bool> {
    // Hold the session lock across the bounded input pull so stopping or
    // replacing a take cannot redirect an already-dequeued block.
    let mut slot = session
        .lock()
        .map_err(|_| anyhow::anyhow!("recording session lock poisoned"))?;
    let Some(active) = slot.as_mut().filter(|take| take.accepts_live_input()) else {
        return Ok(false);
    };
    let block = crate::audio_driver_host::poll_input(driver_handle);
    if block.dropped_blocks > 0 {
        active.stop_live_input();
        anyhow::bail!(
            "Audio input dropped {} block(s); recording stopped at the last contiguous audio",
            block.dropped_blocks
        );
    }
    if block.interleaved.is_empty() {
        return Ok(false);
    }
    if block.channel_count != u32::from(active.channel_count()) {
        active.stop_live_input();
        anyhow::bail!("Audio input channel layout changed during recording");
    }
    if let Err(error) = active.append_interleaved(&block.interleaved) {
        active.stop_live_input();
        anyhow::bail!("Recording input failed: {error:?}");
    }
    Ok(true)
}

struct UnsavedCapture {
    source: PathBuf,
    media: Vec<PathBuf>,
    _lease: recording_stream::CaptureLease,
}

impl HirariCore {
    fn capture_bounce_session(&self) -> &crate::bounce_driver::BounceSession {
        let handle = self.engine.get_core().bounce_session_state() as *mut std::ffi::c_void;
        crate::bounce_driver::bounce_session(handle).expect("live engine owns a bounce session")
    }

    fn start_capture_session(
        &self,
        sample_rate: f32,
        channels: u16,
        max_frames: usize,
        allow_format_change: bool,
        start: impl FnOnce(&mut recording_session::RecordingSession)
            -> Result<(), recording_session::RecordingSessionError>,
    ) -> anyhow::Result<()> {
        let mut slot = self
            .recording_session
            .lock()
            .map_err(|_| anyhow::anyhow!("recording session lock poisoned"))?;
        let reservation = self.capture_bounce_session()
            .reserve_recording()
            .map_err(anyhow::Error::msg)?;
        let session = if let Some(session) = slot.as_mut() {
            if allow_format_change {
                session.set_preview_format(sample_rate, channels, max_frames)
                    .map_err(|error| anyhow::anyhow!("recording format rejected: {error:?}"))?;
            } else {
                anyhow::ensure!(
                    session.configuration_matches(sample_rate, channels, max_frames),
                    "recording format changed; restart the recording session",
                );
            }
            start(session)
                .map_err(|error| anyhow::anyhow!("recording session start failed: {error:?}"))?;
            session
        } else {
            let mut session =
                recording_session::RecordingSession::try_new(sample_rate, channels, max_frames)
                    .map_err(|error| anyhow::anyhow!("recording session setup failed: {error:?}"))?;
            start(&mut session)
                .map_err(|error| anyhow::anyhow!("recording session start failed: {error:?}"))?;
            slot.insert(session)
        };
        session.reserve_engine(reservation);
        // The poller holds this same lock when it dequeues input.
        self.discard_pending_recording_input();
        if let Ok(mut error) = self.recorder_error.lock() {
            error.take();
        }
        self.ensure_recorder_poller();
        Ok(())
    }

    fn remember_unsaved_capture(
        &self,
        source: PathBuf,
        media: Vec<PathBuf>,
        lease: recording_stream::CaptureLease,
    ) {
        if let Ok(mut captures) = self.unsaved_captures.lock() {
            captures.push(UnsavedCapture { source, media, _lease: lease });
        }
    }

    fn acknowledge_saved_recordings(&self, path: &str, document: &ProjectDocument) {
        let Ok(mut captures) = self.unsaved_captures.lock() else { return };
        if captures.is_empty() {
            return;
        }
        let parent = crate::support_parent_dir::parent_or_dot(Path::new(path));
        let parent = parent.canonicalize().unwrap_or_else(|_| parent.to_path_buf());
        let referenced: HashSet<_> = document.regions.iter()
            .map(|region| parent.join(&region.path))
            .collect();
        captures.retain(|capture| {
            if !capture.media.iter().all(|media| referenced.contains(media) && media.is_file()) {
                return true;
            }
            if let Err(error) = recording_stream::mark_capture_saved(&capture.source) {
                log::warn!("Could not acknowledge saved recording {}: {error}", capture.source.display());
                return true;
            }
            false
        });
    }

    fn release_unsaved_recordings(&self) {
        if let Ok(mut captures) = self.unsaved_captures.lock() {
            captures.clear();
        }
    }

    fn record_comping_history(&self, before: crate::comping::CompingOrchestrator) {
        let depth = self.engine_opt().map(|engine| engine.get_undo_count());
        self.record_comping_history_with_undo_depth(before, depth);
    }

    pub(crate) fn record_comping_history_with_undo_depth(
        &self,
        before: crate::comping::CompingOrchestrator,
        native_undo_depth: Option<u32>,
    ) {
        let after = self.comping_snapshot_json();
        let Ok(after) = serde_json::from_str::<crate::comping::CompingOrchestrator>(&after) else {
            return;
        };
        if before.takes == after.takes && before.current_comp == after.current_comp {
            return;
        }
        if let Ok(mut history) = self.comping_history.lock() {
            history.push(crate::CompingHistoryEntry { before, after, native_undo_depth });
        }
        if let Ok(mut redo) = self.comping_redo_history.lock() {
            redo.clear();
        }
    }

    /// Production-facing capture entry point. The legacy preview-named
    /// methods remain below as compatibility shims for older integrations.
    pub fn start_recording_capture(
        &self,
        sample_rate: f32,
        channels: u16,
        max_frames: usize,
        start_sample: u64,
    ) -> anyhow::Result<()> {
        self.start_recording_preview(sample_rate, channels, max_frames, start_sample)
    }

    /// Starts capture after discarding exactly `count_in_frames` of driver
    /// input. This is the command-facing count-in path; the metronome remains
    /// a native audio signal while the recording spool opens only on the
    /// first post-count-in frame.
    pub fn start_recording_capture_with_count_in(
        &self,
        sample_rate: f32,
        channels: u16,
        max_frames: usize,
        start_sample: u64,
        count_in_frames: u64,
    ) -> anyhow::Result<()> {
        let start_sample = start_sample.saturating_sub(self.input_latency_frames(sample_rate));
        self.start_capture_session(sample_rate, channels, max_frames, false, |session| {
            session.start_with_count_in(start_sample, count_in_frames)
        })
    }

    pub fn start_recording_capture_with_punch(
        &self,
        sample_rate: f32,
        channels: u16,
        max_frames: usize,
        current_sample: u64,
        punch_in_sample: u64,
        punch_out_sample: u64,
    ) -> anyhow::Result<()> {
        self.start_capture_session(sample_rate, channels, max_frames, false, |session| {
            session.start_with_punch(current_sample, punch_in_sample, punch_out_sample)
        })
    }

    pub fn poll_recording_capture(&self) -> anyhow::Result<bool> {
        // While the dedicated poller owns the input queue, the timer
        // path only surfaces its captured errors.
        if self
            .recorder_poller_started
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            if let Ok(mut slot) = self.recorder_error.lock() {
                if let Some(error) = slot.take() {
                    return Err(anyhow::anyhow!(error));
                }
            }
            return Ok(false);
        }
        self.poll_recording_preview()
    }

    /// Starts the dedicated recording poll worker (once per handle). It
    /// pulls driver input into the recording session continuously while a
    /// session is active, so a busy UI thread cannot drop take blocks the
    /// way the timer-polled path could. The worker exits on handle drop.
    fn ensure_recorder_poller(&self) {
        if self
            .recorder_poller_started
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Relaxed,
            )
            .is_err()
        {
            return;
        }
        let session = self.recording_session.clone();
        let handle = self.driver_handle();
        let stop = self.recorder_stop.clone();
        let error = self.recorder_error.clone();
        let worker = std::thread::Builder::new()
            .name("hirari-recording-poller".to_owned())
            .spawn(move || loop {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                match recorder_poll_once(&session, handle) {
                    Ok(true) => {}
                    Ok(false) => {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                    Err(message) => {
                        if let Ok(mut slot) = error.lock() {
                            *slot = Some(message.to_string());
                        }
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                }
            })
            .expect("recording poller thread must spawn");
        *self.recorder_poller.lock().unwrap_or_else(|error| error.into_inner()) = Some(worker);
    }

    pub fn recording_capture_auto_stop_requested(&self) -> bool {
        self.recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.auto_stop_requested()))
            .unwrap_or(false)
    }

    pub fn set_recording_capture_cycle_range(&self, range: Option<(u64, u64)>) -> bool {
        self.recording_session
            .lock()
            .ok()
            .and_then(|mut slot| slot.as_mut().map(|session| session.set_cycle_range(range)))
            .unwrap_or(false)
    }

    pub fn recording_capture_cycle_range(&self) -> Option<(u64, u64)> {
        self.recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().and_then(|session| session.cycle_range()))
    }

    pub fn commit_recording_capture_to_track(
        &self,
        track_id: u32,
        project_path: Option<&str>,
    ) -> anyhow::Result<usize> {
        self.commit_recording_preview_to_track(track_id, project_path)
    }

    pub fn recording_capture_waveform(&self, point_count: usize) -> Vec<f32> {
        self.recording_preview_waveform(point_count)
    }
}

#[path = "hirari_core_recording_batch.rs"]
mod recording_batch;
pub use recording_batch::PendingRecordingBatch;

#[path = "hirari_core_recording_preview.rs"]
mod preview_methods;
pub use preview_methods::PreparedRecordingRecovery;
include!("hirari_core_comping_methods.rs");
