use std::fs::{self, File, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum Codec {
    WAV,
    AIFF,
    FLAC,
    MP3,
    AAC,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ExportJob {
    pub name: String,
    pub codec: Codec,
    pub bit_depth: u32,
    pub sample_rate: u32,
    pub normalize: bool,
    pub lufs_target: f32, // INDUSTRIAL: Added loudness target for professional delivery.
    /// Lossy bitrate in kbps; only meaningful for MP3/AAC jobs. Missing
    /// in older job JSON (serde default 0 = unset, rejected at enqueue
    /// for lossy codecs, ignored for WAV/AIFF/FLAC).
    #[serde(default)]
    pub bitrate_kbps: u16,
}
impl ExportJob {
    pub fn validate(&self) -> bool {
        // Mirror the front-queue admission depths (`add_job` /
        // `execute_jobs_with_buffers`): the AIFF writer publishes
        // PCM16 only and the FLAC encoder's intermediate is PCM16,
        // so a 24/32-bit AIFF or FLAC job could never be queued —
        // validating it here (as this used to) let
        // `with_broadcast_preset` build a job the queue silently
        // drops. WAV and the lossy codecs (float intermediates)
        // keep the generic 16/24/32 table the queue admits.
        let depth_admitted = match &self.codec {
            Codec::AIFF | Codec::FLAC => self.bit_depth == 16,
            Codec::WAV | Codec::MP3 | Codec::AAC => {
                matches!(self.bit_depth, 16 | 24 | 32)
            }
        };
        !self.name.trim().is_empty()
            && self.name.len() <= 256
            && depth_admitted
            && (8_000..=384_000).contains(&self.sample_rate)
            && self.lufs_target.is_finite()
            && (-120.0..=0.0).contains(&self.lufs_target)
    }
}
impl ExportJob {
    pub fn with_broadcast_preset(
        name: &str,
        codec: Codec,
        sample_rate: u32,
        bit_depth: u32,
        preset: &str,
    ) -> Option<Self> {
        let lufs_target = broadcast_lufs_target(preset)?;
        let bitrate_kbps = match codec {
            Codec::MP3 => 320,
            Codec::AAC => 256,
            _ => 0,
        };
        let job = Self {
            name: name.trim().to_owned(),
            codec,
            bit_depth,
            sample_rate,
            normalize: true,
            lufs_target,
            bitrate_kbps,
        };
        job.validate().then_some(job)
    }
}
pub fn broadcast_lufs_target(preset: &str) -> Option<f32> {
    match preset.trim().to_ascii_uppercase().as_str() {
        "EBU_R128" | "EBU R128" => Some(-23.0),
        "ATSC_A85" | "ATSC A/85" => Some(-24.0),
        "STREAMING" => Some(-14.0),
        "CD" => Some(-9.0),
        _ => None,
    }
}

/// Post-bounce encode pending for the front async queue job: the engine
/// rendered `scratch_wav` (PCM16 WAV, the only container the bounce
/// worker publishes); the settle path encodes it to `final_path` with
/// the job's codec and deletes the scratch. Set at job start, taken at
/// settle; WAV jobs never set it.
#[derive(Clone, Debug)]
pub struct PendingQueueEncode {
    pub job_name: String,
    pub scratch_wav: PathBuf,
    pub final_path: PathBuf,
}

pub struct ExportOrchestrator {
    pub jobs: Vec<ExportJob>,
    pub last_error: Option<String>,
    pub pending_encode: Option<PendingQueueEncode>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum WavExportError {
    EmptyBuffer,
    InvalidTask,
    InvalidSampleRate,
    InvalidChannelCount,
    IncompleteFrame,
    NonFiniteSample,
    RendererNotConnected,
    SilentBuffer,
    InvalidPath,
    FileTooLarge,
    UnsupportedFormat,
    Io(String),
}

impl WavExportError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::EmptyBuffer => "audio.empty_buffer",
            Self::InvalidTask => "render.invalid_task",
            Self::InvalidSampleRate => "audio.invalid_sample_rate",
            Self::InvalidChannelCount => "audio.invalid_channel_count",
            Self::IncompleteFrame => "audio.incomplete_frame",
            Self::NonFiniteSample => "audio.non_finite_sample",
            Self::RendererNotConnected => "render.renderer_not_connected",
            Self::SilentBuffer => "audio.silent_buffer",
            Self::InvalidPath => "io.invalid_path",
            Self::FileTooLarge => "io.file_too_large",
            Self::UnsupportedFormat => "audio.unsupported_format",
            Self::Io(_) => "io.filesystem",
        }
    }

    pub fn retryable(&self) -> bool {
        matches!(self, Self::RendererNotConnected | Self::Io(_))
    }

    pub fn bridge_error(&self) -> crate::bridge_error::BridgeError {
        crate::bridge_error::BridgeError::new(self.code(), self.code()).retryable(self.retryable())
    }
}

/// Writes interleaved f32 samples as a PCM16 WAV using an atomic replacement.
/// The conversion is deliberately separate from the real-time graph: callers
/// should invoke it from an export worker, never from the audio callback.
pub fn write_wav_pcm16(
    path: &Path,
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
) -> Result<(), WavExportError> {
    write_wav_pcm(path, samples, sample_rate, channels, 16)
}

/// Writes IEEE-754 32-bit float WAV data. This is distinct from the 32-bit
/// integer PCM writer so the file header and payload agree with the export
/// format advertised by the UI.

#[path = "export_writers.rs"]
mod writers;
pub use writers::*;

#[cfg(test)]
mod export_job_validate_tests {
    use super::ExportOrchestrator;
    use super::{Codec, ExportJob};

    fn job(codec: Codec, bit_depth: u32) -> ExportJob {
        ExportJob {
            name: "delivery".into(),
            codec,
            bit_depth,
            sample_rate: 48_000,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 0,
        }
    }

    #[test]
    fn validate_depths_match_the_front_queue_writers() {
        // WAV keeps the generic table the PCM writer accepts;
        // AIFF (PCM16 writer) and FLAC (PCM16 intermediate) admit
        // 16-bit only, exactly like queue admission — a wider
        // depth must not validate into a preset the queue drops.
        assert!(job(Codec::WAV, 24).validate());
        assert!(job(Codec::AIFF, 16).validate());
        assert!(!job(Codec::AIFF, 24).validate());
        assert!(job(Codec::FLAC, 16).validate());
        assert!(!job(Codec::FLAC, 24).validate());
        assert!(!job(Codec::FLAC, 32).validate());
        // Lossy front jobs ride float intermediates, so their
        // admission table stays the generic one (see add_job).
        assert!(job(Codec::MP3, 24).validate());
        assert!(job(Codec::AAC, 32).validate());
        assert!(!job(Codec::WAV, 8).validate());
    }

    #[test]
    fn broadcast_preset_refuses_depths_the_queue_cannot_admit() {
        assert!(
            ExportJob::with_broadcast_preset("mix", Codec::FLAC, 48_000, 24, "STREAMING")
                .is_none()
        );
        assert!(
            ExportJob::with_broadcast_preset("mix", Codec::AIFF, 48_000, 24, "STREAMING")
                .is_none()
        );
        assert!(
            ExportJob::with_broadcast_preset("mix", Codec::FLAC, 48_000, 16, "STREAMING")
                .is_some()
        );
        assert!(
            ExportJob::with_broadcast_preset("mix", Codec::WAV, 48_000, 24, "STREAMING")
                .is_some()
        );
    }

    #[test]
    fn audit_refuses_a_manually_queued_wide_aiff_job() {
        // `jobs` is a public field, so admission can be bypassed by
        // pushing directly; the audit must not bless a depth the
        // execution path refuses.
        let mut orchestrator = ExportOrchestrator::new();
        orchestrator.jobs.push(job(Codec::AIFF, 24));
        assert!(!orchestrator.audit_export());
        let mut orchestrator = ExportOrchestrator::new();
        orchestrator.jobs.push(job(Codec::AIFF, 16));
        assert!(orchestrator.audit_export());
    }
}
