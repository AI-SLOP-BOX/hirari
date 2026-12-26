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
