//! Finalize, split and decode a take away from the live project graph.
use super::*;
use crate::region_jobs::PreparedRegionAudio;

type Routes = Vec<(u32, Vec<u16>)>;
type BatchResult = anyhow::Result<PreparedRecordingBatch>;

/// One scored window per entry: `(start_sample, end_sample, scores)` with
/// scores in cycle-pass order. Fed to `CompingOrchestrator::auto_select_take`
/// per window inside the same undo transaction that places the takes.
type AutoCompWindowScores = Vec<(u64, u64, Vec<comping::ScoredTake>)>;

/// Auto-comp scoring window at cycle finalize (~85 ms at 48 kHz). Adjacent
/// windows that pick the same take are coalesced into one comp segment, so
/// this bounds pick resolution, not segment count growth in steady picks.
const AUTO_COMP_WINDOW_FRAMES: u64 = 4096;
/// Scoring refuses (and finalize falls back to the legacy last-take comp)
/// beyond this many windows rather than holding unbounded score tables for
/// multi-hour cycles.
const AUTO_COMP_MAX_WINDOWS: usize = 65_536;
type RecordingSessionSlot = std::sync::Mutex<Option<recording_session::RecordingSession>>;

pub struct PendingRecordingBatch {
    result: std::sync::mpsc::Receiver<BatchResult>,
    session: std::sync::Weak<RecordingSessionSlot>,
}

struct PreparedRecordingBatch {
    start_sample: u64,
    frames: u64,
    cycle_range: Option<(u64, u64)>,
    source: PathBuf,
    lease: Option<recording_stream::CaptureLease>,
    sample_rate: f32,
    targets: Vec<usize>,
    published: Vec<(u32, PathBuf)>,
    decoded: Vec<PreparedRegionAudio>,
    keep_files: bool,
}

impl Drop for PreparedRecordingBatch {
    fn drop(&mut self) {
        self.decoded.clear();
        if !self.keep_files {
            for (_, path) in &self.published {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn validate_routes(track_input_channels: &[(u32, Vec<u16>)]) -> anyhow::Result<()> {
    if track_input_channels.is_empty() || track_input_channels.len() > 32 {
        return Err(anyhow::anyhow!("recording target count is invalid"));
    }
    let mut tracks = std::collections::HashSet::with_capacity(track_input_channels.len());
    if track_input_channels.iter().any(|(track, inputs)| {
        *track == 0
            || !tracks.insert(*track)
            || !(1..=32).contains(&inputs.len())
            || inputs.iter().any(|input| *input >= 32)
            || inputs
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != inputs.len()
    }) {
        return Err(anyhow::anyhow!("multi-track recording route is invalid"));
    }

    Ok(())
}

fn prepare_recording_batch(
    take: preview_methods::StoppedRecordingTake,
    track_input_channels: &[(u32, Vec<u16>)],
    targets: Vec<usize>,
    project_path: Option<&str>,
) -> BatchResult {
    let region = take.region;
    // The spool header check below admits only the shared
    // 8_000..=384_000 Hz range (as does the preview recorder that produced
    // the region), so this gate must not admit rates that check refuses.
    if !region.sample_rate.is_finite()
        || !(8_000.0..=384_000.0).contains(&region.sample_rate)
        || region.channels == 0
        || region.channels > 32
        || track_input_channels
            .iter()
            .any(|(_, inputs)| inputs.iter().any(|channel| *channel >= region.channels))
    {
        return Err(anyhow::anyhow!(
            "multi-track recording input format is invalid"
        ));
    }
    let captured_frame_count = take.frames;
    region
        .start_sample
        .checked_add(captured_frame_count)
        .ok_or_else(|| anyhow::anyhow!("recorded take sample range overflowed"))?;
    let source = &take.path;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| anyhow::anyhow!("recording timestamp unavailable: {error}"))?
        .as_nanos();
    let output_dir = recording_stream::recording_output_directory(project_path)?;

    let mut published = Vec::with_capacity(track_input_channels.len());
    let mut temporary_channels = Vec::with_capacity(track_input_channels.len());
    let split_result = (|| -> anyhow::Result<()> {
        use std::io::{Read, Seek, SeekFrom};

        let mut source_file = std::fs::File::open(&source)?;
        let mut header = [0u8; 80];
        source_file.read_exact(&mut header)?;
        if (&header[0..4] != b"RIFF" && &header[0..4] != b"RF64")
            || &header[8..12] != b"WAVE"
            || &header[48..52] != b"fmt "
            || &header[72..76] != b"data"
            || !matches!(
                (
                    u16::from_le_bytes([header[56], header[57]]),
                    u16::from_le_bytes([header[70], header[71]])
                ),
                (1, 16) | (3, 32)
            )
        {
            anyhow::bail!("multi-track recording spool format is unsupported");
        }
        let source_format = u16::from_le_bytes([header[56], header[57]]);
        let source_channels = u16::from_le_bytes([header[58], header[59]]);
        let sample_rate = u32::from_le_bytes([header[60], header[61], header[62], header[63]]);
        let block_align = u16::from_le_bytes([header[68], header[69]]);
        let bits_per_sample = u16::from_le_bytes([header[70], header[71]]);
        let data_bytes = if &header[0..4] == b"RF64" {
            u64::from_le_bytes(header[28..36].try_into().unwrap())
        } else {
            u32::from_le_bytes(header[76..80].try_into().unwrap()) as u64
        };
        let bytes_per_sample = match (source_format, bits_per_sample) {
            (1, 16) => 2usize,
            (3, 32) => 4usize,
            _ => 0,
        };
        let expected_align = u32::from(source_channels)
            .checked_mul(bytes_per_sample as u32)
            .unwrap_or(0);
        // Zero guards first: the frame division below must never see
        // block_align == 0, and the comparison must not depend on
        // three separated clauses staying in sync.
        if block_align == 0
            || source_channels == 0
            || bytes_per_sample == 0
            || source_channels != region.channels
            || !(8_000..=384_000).contains(&sample_rate)
            || u32::from(block_align) != expected_align
            || data_bytes == 0
            || data_bytes % u64::from(block_align) != 0
            || source_file.metadata()?.len() < 80u64.saturating_add(data_bytes)
        {
            anyhow::bail!("multi-track recording spool metadata is invalid");
        }
        let frame_count = data_bytes / u64::from(block_align);
        if frame_count != captured_frame_count {
            anyhow::bail!("recording spool frame count changed");
        }
        source_file.seek(SeekFrom::Start(80))?;

        let mut writers = Vec::with_capacity(track_input_channels.len());
        for (route_index, (track_id, input_channels)) in track_input_channels.iter().enumerate() {
            let path = output_dir.join(format!(
                "hirari-recording-{}-track-{}-inputs-{}-{stamp}-{route_index}.wav",
                std::process::id(),
                track_id,
                input_channels
                    .iter()
                    .map(|channel| (channel + 1).to_string())
                    .collect::<Vec<_>>()
                    .join("-")
            ));
            let writer = crate::recording_stream::StreamingRecordingWriter::create_float32(
                &path,
                sample_rate,
                input_channels.len() as u16,
            )
            .map_err(|error| anyhow::anyhow!("recording channel spool setup failed: {error:?}"))?;
            let mut temporary_path = path.clone();
            temporary_path.set_extension("wav.part");
            temporary_channels.push(temporary_path);
            writers.push((
                *track_id,
                path,
                input_channels
                    .iter()
                    .map(|channel| *channel as usize)
                    .collect::<Vec<_>>(),
                writer,
            ));
        }

        const CHUNK_FRAMES: usize = 4096;
        let source_frame_bytes = source_channels as usize * bytes_per_sample;
        let mut source_bytes = vec![0u8; CHUNK_FRAMES * source_frame_bytes];
        let mut channel_samples = writers
            .iter()
            .map(|writer| Vec::<u8>::with_capacity(CHUNK_FRAMES * writer.2.len() * 4))
            .collect::<Vec<_>>();
        let mut frames_left = frame_count;
        while frames_left > 0 {
            let frames = frames_left.min(CHUNK_FRAMES as u64) as usize;
            let byte_count = frames * source_frame_bytes;
            source_file.read_exact(&mut source_bytes[..byte_count])?;
            for route_index in 0..writers.len() {
                let input_channels = &writers[route_index].2;
                let samples = &mut channel_samples[route_index];
                samples.clear();
                for frame in 0..frames {
                    for input_channel in input_channels {
                        let offset =
                            (frame * source_channels as usize + input_channel) * bytes_per_sample;
                        if bytes_per_sample == 2 {
                            let pcm = i16::from_le_bytes([
                                source_bytes[offset],
                                source_bytes[offset + 1],
                            ]);
                            samples.extend_from_slice(&(pcm as f32 / 32768.0).to_le_bytes());
                        } else {
                            samples.extend_from_slice(&source_bytes[offset..offset + 4]);
                        }
                    }
                }
                writers[route_index]
                    .3
                    .append_float32_interleaved(samples)
                    .map_err(|error| {
                        anyhow::anyhow!("recording channel write failed: {error:?}")
                    })?;
            }
            frames_left -= frames as u64;
        }

        for (track_id, _path, _input_channels, writer) in writers {
            let final_path = writer
                .finalize()
                .map_err(|error| anyhow::anyhow!("recording channel publish failed: {error:?}"))?;
            published.push((track_id, final_path));
        }
        Ok(())
    })();
    if let Err(error) = split_result {
        for (_, path) in published.drain(..) {
            let _ = std::fs::remove_file(path);
        }
        for path in temporary_channels.drain(..) {
            let _ = std::fs::remove_file(path);
        }
        return Err(error);
    }

    let mut batch = PreparedRecordingBatch {
        start_sample: region.start_sample,
        frames: captured_frame_count,
        cycle_range: take.cycle_range,
        source: take.path,
        lease: Some(take.lease),
        sample_rate: region.sample_rate,
        targets,
        published,
        decoded: Vec::new(),
        keep_files: false,
    };
    for (_, path) in &batch.published {
        let path = path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("recording path is not UTF-8"))?;
        batch.decoded.push(
            PreparedRegionAudio::decode(path)
                .ok_or_else(|| anyhow::anyhow!("recorded audio could not be decoded: {path}"))?,
        );
    }
    Ok(batch)
}

impl HirariCore {
    fn recording_batch_targets(&self, routes: &[(u32, Vec<u16>)]) -> anyhow::Result<Vec<usize>> {
        validate_routes(routes)?;
        let engine = self
            .engine_opt()
            .ok_or_else(|| anyhow::anyhow!("audio engine is unavailable"))?;
        let host = crate::get_unified_engine(engine).host();
        Ok(routes
            .iter()
            .map(|(id, _)| crate::region_jobs::recording_track_identity(host, *id))
            .collect())
    }

    /// Synchronous entry point for control-plane integrations.
    pub fn commit_recording_capture_to_tracks(
        &self,
        routes: &[(u32, Vec<u16>)],
        project_path: Option<&str>,
    ) -> anyhow::Result<usize> {
        let targets = self.recording_batch_targets(routes)?;
        let take = self.stop_recording_take()?;
        self.publish_recording_batch(prepare_recording_batch(
            take,
            routes,
            targets,
            project_path,
        )?)
    }

    /// Stop accepting samples immediately, then finalize, split and decode on
    /// a worker that never accesses the live project or device host.
    pub fn queue_recording_batch(
        &self,
        routes: Routes,
        project_path: Option<String>,
    ) -> anyhow::Result<PendingRecordingBatch> {
        let targets = self.recording_batch_targets(&routes)?;
        let (submit, stop) = std::sync::mpsc::sync_channel::<(
            recording_session::PendingRecordingStop,
            Option<(u64, u64)>,
        )>(1);
        let (done, result) = std::sync::mpsc::sync_channel(1);
        let session = self.recording_session.clone();
        let worker = std::thread::Builder::new()
            .name("hirari-recording-prepare".into())
            .spawn(move || {
                let Ok((pending, cycle_range)) = stop.recv() else {
                    return;
                };
                let (finished, lease) = pending.finish();
                let take = (|| {
                    let mut slot = session
                        .lock()
                        .map_err(|_| anyhow::anyhow!("recording session lock poisoned"))?;
                    let session = slot
                        .as_mut()
                        .ok_or_else(|| anyhow::anyhow!("recording session was replaced"))?;
                    let region = session.complete_stop(finished).map_err(|error| {
                        anyhow::anyhow!("recording finalization failed: {error:?}")
                    })?;
                    let path = session
                        .last_spool_path()
                        .ok_or_else(|| anyhow::anyhow!("finalized recording has no spool path"))?
                        .to_path_buf();
                    Ok(preview_methods::StoppedRecordingTake {
                        region,
                        path,
                        frames: session.captured_frame_count(),
                        cycle_range,
                        lease,
                    })
                })();
                let prepared = take.and_then(|take| {
                    prepare_recording_batch(take, &routes, targets, project_path.as_deref())
                });
                let _ = done.send(prepared);
            });
        if let Err(error) = worker {
            // If no worker can start, finish the raw capture so its audio is
            // still recoverable and recording does not continue behind the UI.
            if let Err(stop_error) = self.stop_recording_take() {
                return Err(anyhow::anyhow!(
                    "recording preparation worker failed to spawn: {error}; \
                     stopping the raw capture also failed: {stop_error}"
                ));
            }
            return Err(error.into());
        }
        let mut slot = self
            .recording_session
            .lock()
            .map_err(|_| anyhow::anyhow!("recording session lock poisoned"))?;
        let session = slot
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("recording session is not active"))?;
        let cycle_range = session.cycle_range();
        let pending = session
            .begin_stop()
            .map_err(|error| anyhow::anyhow!("recording stop failed: {error:?}"))?;
        submit
            .send((pending, cycle_range))
            .map_err(|_| anyhow::anyhow!("recording preparation worker stopped"))?;
        Ok(PendingRecordingBatch {
            result,
            session: std::sync::Arc::downgrade(&self.recording_session),
        })
    }

    /// Only the control thread attaches regions. Leave any edit gesture's
    /// undo transaction alone and retry on a later poll.
    pub fn poll_recording_batch(
        &self,
        batch: &PendingRecordingBatch,
    ) -> Option<anyhow::Result<usize>> {
        if !batch
            .session
            .ptr_eq(&std::sync::Arc::downgrade(&self.recording_session))
        {
            return Some(Err(anyhow::anyhow!("recording belongs to another session")));
        }
        if self
            .engine_opt()
            .is_some_and(|engine| engine.is_undo_transaction_active())
        {
            return None;
        }
        match batch.result.try_recv() {
            Ok(result) => Some(result.and_then(|prepared| self.publish_recording_batch(prepared))),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Some(Err(anyhow::anyhow!("recording preparation worker stopped")))
            }
        }
    }

    fn publish_recording_batch(&self, mut batch: PreparedRecordingBatch) -> anyhow::Result<usize> {
        let _project = self
            .project_transaction
            .lock()
            .map_err(|_| anyhow::anyhow!("project transaction lock poisoned"))?;
        let engine = self
            .engine_opt()
            .ok_or_else(|| anyhow::anyhow!("audio engine is unavailable"))?;
        if engine.is_undo_transaction_active() {
            anyhow::bail!("finish the current edit before placing the recording");
        }
        if (engine.get_sample_rate() - f64::from(batch.sample_rate)).abs() >= 0.5 {
            anyhow::bail!("project sample rate changed while preparing the recording");
        }
        let host = crate::get_unified_engine(engine).host();
        if batch
            .published
            .iter()
            .zip(&batch.targets)
            .any(|((id, _), identity)| {
                *identity == 0
                    || crate::region_jobs::recording_track_identity(host, *id) != *identity
            })
        {
            anyhow::bail!("a recording track was removed or replaced");
        }

        let comping_before =
            serde_json::from_str::<comping::CompingOrchestrator>(&self.comping_snapshot_json())
                .map_err(|error| {
                    anyhow::anyhow!("comping snapshot is invalid before recording: {error}")
                })?;
        self.begin_undo_transaction("Record Audio Tracks");
        if !engine.is_undo_transaction_active() {
            anyhow::bail!("could not start recording undo transaction");
        }
        batch.keep_files = true;
        let result = (|| {
            let mut initial_regions = Vec::with_capacity(batch.published.len());
            for (((track_id, path), identity), decoded) in batch
                .published
                .iter()
                .zip(&batch.targets)
                .zip(std::mem::take(&mut batch.decoded))
            {
                let path = path
                    .to_str()
                    .ok_or_else(|| anyhow::anyhow!("recording path is not UTF-8"))?;
                let region_id = decoded
                    .commit(host, *track_id, *identity, path, batch.start_sample)
                    .ok_or_else(|| {
                        anyhow::anyhow!("one or more recorded tracks could not be imported")
                    })?;
                initial_regions.push(comping::TakeRegion {
                    track_id: *track_id,
                    region_id,
                });
            }
            let recorded_takes = self.place_recording_cycle_takes(&batch, &initial_regions)?;
            // Score the passes from their committed regions before the comp
            // is registered, still inside this undo transaction. An empty
            // result (single pass, or any audio/layout inconsistency) keeps
            // registration on the legacy last-take path unchanged.
            let window_scores = self.cycle_auto_comp_window_scores(engine, &recorded_takes);
            if !self.register_recording_cycle_takes(&recorded_takes, &window_scores) {
                anyhow::bail!("recorded cycle takes could not be registered atomically");
            }
            if !self.end_undo_transaction() {
                if self.restore_comping_snapshot_json(
                    &serde_json::to_string(&comping_before).unwrap_or_default(),
                ) {
                    anyhow::bail!("multi-track recording undo transaction failed");
                }
                anyhow::bail!(
                    "multi-track recording undo transaction failed; \
                     restoring the previous comping snapshot also failed"
                );
            }
            Ok(())
        })();
        if let Err(error) = result {
            // Only remove split media if native rollback confirmed that no
            // imported region still owns it. The original capture is retained.
            batch.keep_files = !self.abort_undo_transaction();
            return Err(error);
        }
        let undo_depth = engine.get_undo_count();
        self.record_comping_history_with_undo_depth(comping_before, Some(undo_depth));
        if let Ok(mut slot) = self.recording_session.lock() {
            if let Some(session) = slot
                .as_mut()
                .filter(|session| session.last_spool_path() == Some(batch.source.as_path()))
            {
                if !session.mark_committed() {
                    log::warn!(
                        "Recording {} was imported but could not be marked committed; \
                         keeping the unsaved capture bookkeeping",
                        batch.source.display()
                    );
                }
            }
        }
        if let Some(lease) = batch.lease.take() {
            self.remember_unsaved_capture(
                batch.source.clone(),
                batch.published.iter().map(|(_, path)| path.clone()).collect(),
                lease,
            );
        }
        Ok(batch.frames.min(usize::MAX as u64) as usize)
    }

    /// Per-window RMS scores for the cycle passes, read back from the take
    /// regions that were just committed and split (the same
    /// `get_region_audio_interleaved_range` mapping flatten uses). Windows
    /// tile the union of the new takes, split first at every take boundary
    /// (so a pre-cycle pickup stays its own window) and then every
    /// `AUTO_COMP_WINDOW_FRAMES`. A take's window score pools every sample
    /// of every one of its regions overlapping the window across its
    /// tracks/channels: louder audio scores higher, silence scores 0.
    /// Scores are emitted in pass order, so an all-equal window (e.g. all
    /// silence) resolves through `auto_select_take`'s last-maximal rule to
    /// the last pass — the same take legacy finalize selected.
    ///
    /// Returns an empty vec on any inconsistency (unreadable region audio,
    /// missing layout entry, non-finite energy, too many windows); the
    /// caller then keeps the legacy last-take comp instead of failing the
    /// recording. Single-pass batches never reach the audio reads.
    fn cycle_auto_comp_window_scores(
        &self,
        engine: &crate::AudioEngine,
        takes: &[comping::Take],
    ) -> AutoCompWindowScores {
        if takes.len() < 2 {
            return Vec::new();
        }
        let union_start = takes.iter().map(|take| take.start_sample).min().unwrap_or(0);
        let union_end = takes.iter().map(|take| take.end_sample).max().unwrap_or(0);
        if union_end <= union_start {
            return Vec::new();
        }
        let mut boundaries = vec![union_start, union_end];
        for take in takes {
            boundaries.push(take.start_sample.clamp(union_start, union_end));
            boundaries.push(take.end_sample.clamp(union_start, union_end));
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        let mut windows: Vec<(u64, u64)> = Vec::new();
        for pair in boundaries.windows(2) {
            let (mut start, end) = (pair[0], pair[1]);
            while start < end {
                let window_end = start.saturating_add(AUTO_COMP_WINDOW_FRAMES).min(end);
                windows.push((start, window_end));
                if windows.len() > AUTO_COMP_MAX_WINDOWS {
                    return Vec::new();
                }
                start = window_end;
            }
        }
        if windows.is_empty() {
            return Vec::new();
        }
        let window_starts: Vec<u64> = windows.iter().map(|window| window.0).collect();

        let layout: Vec<serde_json::Value> =
            match serde_json::from_str(&self.get_project_layout_json()) {
                Ok(layout) => layout,
                Err(_) => return Vec::new(),
            };
        let layout_region =
            |track_id: u32, region_id: u32| -> Option<(u64, u64, u64)> {
                let track = layout
                    .iter()
                    .find(|track| track["id"].as_u64() == Some(u64::from(track_id)))?;
                let region = track["regions"].as_array()?.iter().find(|region| {
                    region["id"].as_u64() == Some(u64::from(region_id))
                })?;
                Some((
                    region["start"].as_u64()?,
                    region["len"].as_u64().unwrap_or(0),
                    region["source_offset"].as_u64().unwrap_or(0),
                ))
            };

        let mut energy = vec![vec![0f64; takes.len()]; windows.len()];
        let mut counts = vec![vec![0u64; takes.len()]; windows.len()];
        const READ_CHUNK_FRAMES: u64 = 8192;
        for (take_index, take) in takes.iter().enumerate() {
            if take.regions.is_empty() {
                return Vec::new();
            }
            for take_region in &take.regions {
                let Some((region_start, region_len, source_offset)) =
                    layout_region(take_region.track_id, take_region.region_id)
                else {
                    return Vec::new();
                };
                let channels =
                    engine.get_region_channel_count(take_region.track_id, take_region.region_id);
                if channels == 0 || channels > 32 {
                    return Vec::new();
                }
                let Some(region_end) = region_start.checked_add(region_len) else {
                    return Vec::new();
                };
                let overlap_start = region_start.max(take.start_sample);
                let overlap_end = region_end.min(take.end_sample);
                if overlap_start >= overlap_end {
                    continue;
                }
                let mut source_frame = match source_offset
                    .checked_add(overlap_start - region_start)
                {
                    Some(frame) => frame,
                    None => return Vec::new(),
                };
                let mut timeline = overlap_start;
                while timeline < overlap_end {
                    let frames = (overlap_end - timeline).min(READ_CHUNK_FRAMES);
                    let audio = engine.get_region_audio_interleaved_range(
                        take_region.track_id,
                        take_region.region_id,
                        source_frame,
                        frames as u32,
                        channels,
                    );
                    let channels_usize = channels as usize;
                    if audio.len() != frames as usize * channels_usize {
                        return Vec::new();
                    }
                    let mut done = 0usize;
                    while done < frames as usize {
                        let pos = timeline + done as u64;
                        let window_index = window_starts.partition_point(|&start| start <= pos);
                        if window_index == 0 || window_index > windows.len() {
                            return Vec::new();
                        }
                        let window_index = window_index - 1;
                        let slice_frames = ((windows[window_index].1 - pos) as usize)
                            .min(frames as usize - done);
                        if slice_frames == 0 {
                            return Vec::new();
                        }
                        let slice_start = done * channels_usize;
                        let slice = &audio[slice_start..slice_start + slice_frames * channels_usize];
                        energy[window_index][take_index] += slice
                            .iter()
                            .filter(|sample| sample.is_finite())
                            .map(|sample| f64::from(*sample) * f64::from(*sample))
                            .sum::<f64>();
                        if !energy[window_index][take_index].is_finite() {
                            return Vec::new();
                        }
                        counts[window_index][take_index] += slice.len() as u64;
                        done += slice_frames;
                    }
                    timeline += frames;
                    source_frame += frames;
                }
            }
        }

        windows
            .iter()
            .enumerate()
            .map(|(window_index, &(start, end))| {
                let scores = takes
                    .iter()
                    .enumerate()
                    .map(|(take_index, take)| {
                        let score = if counts[window_index][take_index] > 0 {
                            (energy[window_index][take_index]
                                / counts[window_index][take_index] as f64)
                                .sqrt() as f32
                        } else {
                            0.0
                        };
                        comping::ScoredTake {
                            take_id: take.id,
                            score,
                        }
                    })
                    .collect();
                (start, end, scores)
            })
            .collect()
    }

    fn place_recording_cycle_takes(
        &self,
        batch: &PreparedRecordingBatch,
        initial_regions: &[comping::TakeRegion],
    ) -> anyhow::Result<Vec<comping::Take>> {
        let start_sample = batch.start_sample;
        let cycle_range = batch.cycle_range;
        let captured_frame_count = batch.frames;
        let published = &batch.published;
        let cycle_lengths = if let Some((cycle_start, cycle_end)) = cycle_range {
            // Cycle playback can begin before the left locator. That first
            // recording pass still runs to the right locator before looping
            // back, so retain the pre-cycle section in the first take and
            // split every later pass at the cycle span.
            if cycle_start < cycle_end && start_sample < cycle_end {
                let first = (cycle_end - start_sample).min(captured_frame_count);
                let span = cycle_end - cycle_start;
                let mut lengths = vec![first];
                let mut remaining = captured_frame_count - first;
                while remaining > 0 {
                    if lengths.len() >= 65_536 {
                        return Err(anyhow::anyhow!(
                            "cycle recording produced too many takes to commit safely"
                        ));
                    }
                    let length = remaining.min(span);
                    lengths.push(length);
                    remaining -= length;
                }
                lengths
            } else {
                vec![captured_frame_count]
            }
        } else {
            vec![captured_frame_count]
        };
        let mut region_ids_by_pass = vec![vec![0u32; published.len()]; cycle_lengths.len()];
        for (track_index, initial) in initial_regions.iter().enumerate() {
            let mut tail_region_id = initial.region_id;
            let mut offset = cycle_lengths[0];
            region_ids_by_pass[0][track_index] = initial.region_id;
            for pass in 1..cycle_lengths.len() {
                let Some(split_sample) = start_sample.checked_add(offset) else {
                    return Err(anyhow::anyhow!("cycle recording sample range overflowed"));
                };
                let Some((track_id, _)) = published.get(track_index) else {
                    return Err(anyhow::anyhow!("cycle recording target was lost"));
                };
                let right_region_id = self.split_region_at_sample_with_right_id(
                    *track_id,
                    tail_region_id,
                    split_sample,
                );
                if right_region_id == 0 {
                    return Err(anyhow::anyhow!("cycle take lane could not be split"));
                }
                region_ids_by_pass[pass][track_index] = right_region_id;
                tail_region_id = right_region_id;
                offset = offset.saturating_add(cycle_lengths[pass]);
            }
        }
        if let Some((cycle_start, _)) = cycle_range {
            for pass in 1..cycle_lengths.len() {
                for (track_index, (track_id, _)) in published.iter().enumerate() {
                    if !self.move_region_to_sample(
                        *track_id,
                        region_ids_by_pass[pass][track_index],
                        cycle_start,
                    ) {
                        return Err(anyhow::anyhow!("cycle take lane could not be positioned"));
                    }
                }
            }
        }
        let take_regions_by_pass = region_ids_by_pass
            .iter()
            .map(|pass_regions| {
                published
                    .iter()
                    .zip(pass_regions)
                    .map(|((track_id, _), region_id)| comping::TakeRegion {
                        track_id: *track_id,
                        region_id: *region_id,
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let first_take_id = self.next_comp_take_id();
        if first_take_id == 0 {
            return Err(anyhow::anyhow!("recorded take identity space is exhausted"));
        }
        let mut recorded_takes = Vec::with_capacity(cycle_lengths.len());
        for (pass, length) in cycle_lengths.iter().enumerate() {
            let take_start = if pass == 0 {
                start_sample
            } else {
                cycle_range.map_or(start_sample, |(start, _)| start)
            };
            let Some(take_end) = take_start.checked_add(*length) else {
                return Err(anyhow::anyhow!("recorded take sample range overflowed"));
            };
            let Some(take_id) = first_take_id.checked_add(pass as u32) else {
                return Err(anyhow::anyhow!("recorded take identity space is exhausted"));
            };
            recorded_takes.push(comping::Take {
                id: take_id,
                name: format!("Take {take_id}"),
                start_sample: take_start,
                end_sample: take_end,
                regions: take_regions_by_pass[pass].clone(),
                lane: false,
            });
        }
        Ok(recorded_takes)
    }
}

#[cfg(test)]
mod recording_batch_sample_rate_tests {
    use super::*;

    const FORMAT_ERROR: &str = "multi-track recording input format is invalid";

    /// Runs the batch preparation up to the first failure for a fabricated
    /// take at `sample_rate` and returns that failure's message. Rates the
    /// format gate admits proceed to the spool open, which fails because
    /// the fabricated spool file was never written.
    fn prepare_failure(sample_rate: f32) -> String {
        let dir = std::env::temp_dir().join(format!(
            "hirari-recording-batch-rate-{}-{}",
            std::process::id(),
            sample_rate.to_bits()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("rate test directory must be creatable");
        let spool_path = dir.join("hirari-capture-pending-rate-test.wav");
        let lease =
            crate::recording_stream::lease_managed_capture(&spool_path)
                .expect("rate test spool lease must be acquirable");
        let take = super::super::preview_methods::StoppedRecordingTake {
            region: crate::recording_session::RecordingPreviewRegion {
                sample_rate,
                channels: 1,
                start_sample: 0,
                samples: vec![0.0],
            },
            path: spool_path,
            frames: 1,
            cycle_range: None,
            lease,
        };
        let project_path = dir
            .join("project.hirari")
            .to_str()
            .expect("temp path must be UTF-8")
            .to_owned();
        let result = prepare_recording_batch(
            take,
            &[(1, vec![0])],
            Vec::new(),
            Some(project_path.as_str()),
        );
        let _ = std::fs::remove_dir_all(&dir);
        match result {
            Err(error) => error.to_string(),
            Ok(_) => panic!("a fabricated take without a spool file must not prepare"),
        }
    }

    #[test]
    fn region_gate_matches_the_spool_and_shared_rate_range() {
        // Below the shared range the region gate itself refuses, exactly
        // like the spool header check further down the same function.
        for rejected in [1.0, 4_000.0, 7_999.9, 384_000.1, f32::NAN, f32::INFINITY] {
            assert_eq!(
                prepare_failure(rejected),
                FORMAT_ERROR,
                "rate {rejected} must fail the format gate"
            );
        }
        // Both ends of the shared range pass the format gate and fail
        // later, at the missing spool file.
        for accepted in [8_000.0, 384_000.0] {
            assert_ne!(
                prepare_failure(accepted),
                FORMAT_ERROR,
                "rate {accepted} must pass the format gate"
            );
        }
    }
}
