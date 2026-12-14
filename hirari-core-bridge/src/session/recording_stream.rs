//! Disk-backed recording spool for long captures.
//!
//! The audio callback must only enqueue validated blocks. This writer is
//! intended for the non-realtime consumer thread: it owns file I/O, sample
//! encoding, header finalization, and atomic publication of the take.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::thread::JoinHandle;
#[derive(Debug, PartialEq, Eq)]
pub enum RecordingStreamError {
    InvalidSampleRate,
    InvalidChannelCount,
    InvalidBlock,
    NonFiniteSample,
    FileTooLarge,
    WriterQueueFull,
    WriterUnavailable,
    WriterPanicked,
    Io(String),
}
impl From<io::Error> for RecordingStreamError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

pub struct StreamingRecordingWriter {
    file: File,
    temp_path: PathBuf,
    final_path: PathBuf,
    sample_rate: u32,
    channels: u16,
    sample_format: RecordingSampleFormat,
    frames: u64,
    finalized: bool,
    preserve_spool_on_drop: bool,
    sample_scratch: Vec<u8>,
}

/// Moves filesystem writes off the UI/control polling path. A bounded queue
/// caps memory use; when storage cannot keep up, capture reports an explicit
/// error instead of blocking the audio callback or silently discarding blocks.
pub struct RecordingWriterWorker {
    sender: Option<SyncSender<Vec<f32>>>,
    worker: Option<JoinHandle<Result<(PathBuf, u64), RecordingStreamError>>>,
    spool_path: PathBuf,
}

impl RecordingWriterWorker {
    const QUEUED_BLOCKS: usize = 16;

    pub fn start(mut writer: StreamingRecordingWriter) -> Result<Self, RecordingStreamError> {
        let spool_path = writer.temp_path.clone();
        let (sender, receiver) = sync_channel::<Vec<f32>>(Self::QUEUED_BLOCKS);
        let worker = std::thread::Builder::new()
            .name("hirari-recording-writer".to_owned())
            .spawn(move || {
                while let Ok(samples) = receiver.recv() {
                    if let Err(error) = writer.append_interleaved(&samples) {
                        writer.preserve_partial_spool();
                        return Err(error);
                    }
                }
                let frames = writer.frames();
                writer.finalize().map(|path| (path, frames))
            })
            .map_err(|error| RecordingStreamError::Io(error.to_string()))?;
        Ok(Self {
            sender: Some(sender),
            worker: Some(worker),
            spool_path,
        })
    }

    pub fn spool_path(&self) -> &Path {
        &self.spool_path
    }

    pub fn append_interleaved(&self, samples: &[f32]) -> Result<(), RecordingStreamError> {
        let sender = self
            .sender
            .as_ref()
            .ok_or(RecordingStreamError::WriterUnavailable)?;
        match sender.try_send(samples.to_vec()) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err(RecordingStreamError::WriterQueueFull),
            Err(TrySendError::Disconnected(_)) => Err(RecordingStreamError::WriterUnavailable),
        }
    }

    pub fn finish(mut self) -> Result<(PathBuf, u64), RecordingStreamError> {
        self.sender.take();
        let worker = self
            .worker
            .take()
            .ok_or(RecordingStreamError::WriterUnavailable)?;
        worker
            .join()
            .map_err(|_| RecordingStreamError::WriterPanicked)?
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RecordingSampleFormat {
    Pcm16,
    Float32,
}

pub(crate) fn recording_storage_root() -> io::Result<PathBuf> {
    let environment_path = |name| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if let Some(path) = environment_path("HIRARI_RECORDING_DIR") {
        return if path.is_absolute() {
            Ok(path)
        } else {
            Ok(std::env::current_dir()?.join(path))
        };
    }
    #[cfg(target_os = "macos")]
    let base = environment_path("HOME").map(|home| home.join("Library/Application Support"));
    #[cfg(target_os = "windows")]
    let base = environment_path("LOCALAPPDATA").or_else(|| environment_path("APPDATA"));
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let base = environment_path("XDG_DATA_HOME")
        .filter(|path| path.is_absolute())
        .or_else(|| environment_path("HOME").map(|home| home.join(".local/share")));
    base.map(|path| path.join("Hirari/Recordings"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Hirari recording storage is unavailable",
            )
        })
}

pub(crate) fn recording_output_directory(project_path: Option<&str>) -> io::Result<PathBuf> {
    let directory = match project_path.filter(|path| !path.trim().is_empty()) {
        Some(path) => {
            crate::support_parent_dir::parent_or_dot(Path::new(path)).join("Audio Recordings")
        }
        None => recording_storage_root()?,
    };
    fs::create_dir_all(&directory)?;
    fs::canonicalize(directory)
}

/// New captures have a separate lease kept through recording, preparation
/// and explicit project save. A process exit releases it without modifying audio.
pub(crate) struct CaptureLease {
    _file: File,
}

pub(crate) fn is_managed_capture(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.starts_with("hirari-capture-pending-")
                && (name.ends_with(".wav") || name.ends_with(".wav.part"))
        })
}

fn capture_sidecar(path: &Path, extension: &str) -> PathBuf {
    if path.extension().is_some_and(|suffix| suffix == "part") {
        path.with_extension("").with_extension(extension)
    } else {
        path.with_extension(extension)
    }
}

pub(crate) fn lease_managed_capture(path: &Path) -> io::Result<CaptureLease> {
    // A saved take is excluded even when no process still holds its lease.
    if capture_sidecar(path, "wav.saved").is_file() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "recording is already saved",
        ));
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(capture_sidecar(path, "wav.lease"))?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid recording lease",
        ));
    }
    file.try_lock()
        .map_err(|error| io::Error::other(error.to_string()))?;
    // Recheck after acquiring the lease: another saver may have raced open.
    if capture_sidecar(path, "wav.saved").is_file() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "recording is already saved",
        ));
    }
    Ok(CaptureLease { _file: file })
}

pub(crate) fn mark_capture_saved(path: &Path) -> io::Result<()> {
    let marker = capture_sidecar(path, "wav.saved");
    let file = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && marker.is_file() => {
            return Ok(())
        }
        Err(error) => return Err(error),
    };
    if let Err(error) = file
        .sync_all()
        .and_then(|()| sync_parent_directory(&marker))
    {
        drop(file);
        let _ = fs::remove_file(marker);
        return Err(error);
    }
    Ok(())
}

/// Structured result of a recovery-candidate scan: the candidates that did
/// open as recoverable audio, the first scan-level error (storage-root
/// resolution or `read_dir` failure) if any, and how many candidate-looking
/// entries had to be skipped because they could not be read. Keeping these
/// distinct prevents an unreadable directory from looking identical to an
/// empty one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecoverableSpoolsDiagnostic {
    pub candidates: Vec<PathBuf>,
    pub root_error: Option<String>,
    pub dropped_count: usize,
}

impl RecoverableSpoolsDiagnostic {
    pub(crate) fn absorb(&mut self, other: Self) {
        self.candidates.extend(other.candidates);
        self.dropped_count += other.dropped_count;
        if self.root_error.is_none() {
            self.root_error = other.root_error;
        }
    }
}

pub(crate) fn recoverable_managed_captures_diagnostic(
    directory: &Path,
) -> RecoverableSpoolsDiagnostic {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            return RecoverableSpoolsDiagnostic {
                candidates: Vec::new(),
                root_error: Some(error.to_string()),
                dropped_count: 0,
            };
        }
    };
    let mut diagnostic = RecoverableSpoolsDiagnostic::default();
    let mut candidates = std::collections::BTreeMap::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                diagnostic.dropped_count += 1;
                continue;
            }
        };
        let path = entry.path();
        if !is_managed_capture(&path) {
            continue;
        }
        if !lease_managed_capture(&path).is_ok_and(|_lease| open_recovery_audio(&path).is_ok()) {
            diagnostic.dropped_count += 1;
            continue;
        }
        let key = capture_sidecar(&path, "wav");
        if key == path {
            candidates.insert(key, path);
        } else {
            candidates.entry(key).or_insert(path);
        }
    }
    diagnostic.candidates = candidates.into_values().collect();
    diagnostic
}

/// Finds crash-surviving recording spools in a directory. A candidate must
/// have a complete supported WAV header and at least one complete frame;
/// malformed partial files are ignored rather than surfaced as recoverable audio.
pub fn recoverable_spools(directory: impl AsRef<Path>) -> Vec<PathBuf> {
    recoverable_spools_diagnostic(directory).candidates
}

pub fn recoverable_spools_diagnostic(directory: impl AsRef<Path>) -> RecoverableSpoolsDiagnostic {
    let entries = match fs::read_dir(directory.as_ref()) {
        Ok(entries) => entries,
        Err(error) => {
            return RecoverableSpoolsDiagnostic {
                candidates: Vec::new(),
                root_error: Some(error.to_string()),
                dropped_count: 0,
            };
        }
    };
    let mut diagnostic = RecoverableSpoolsDiagnostic::default();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                diagnostic.dropped_count += 1;
                continue;
            }
        };
        let path = entry.path();
        let is_candidate = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.starts_with("hirari-capture-")
                    && !name.starts_with("hirari-capture-pending-")
                    && name.ends_with(".wav.part")
            });
        if !is_candidate {
            continue;
        }
        if open_recovery_audio(&path).is_ok() {
            diagnostic.candidates.push(path);
        } else {
            diagnostic.dropped_count += 1;
        }
    }
    diagnostic.candidates.sort();
    diagnostic
}

#[derive(Clone, Copy)]
struct RecoveryAudio {
    channels: u16,
    sample_rate: u32,
    sample_format: RecordingSampleFormat,
    block_align: u16,
    data_offset: u64,
    data_bytes: u64,
}

fn recovery_format(fmt: &[u8; 16]) -> Option<(u16, u32, RecordingSampleFormat, u16)> {
    let format = u16::from_le_bytes(fmt[..2].try_into().ok()?);
    let channels = u16::from_le_bytes(fmt[2..4].try_into().ok()?);
    let sample_rate = u32::from_le_bytes(fmt[4..8].try_into().ok()?);
    let block_align = u16::from_le_bytes(fmt[12..14].try_into().ok()?);
    let bits = u16::from_le_bytes(fmt[14..16].try_into().ok()?);
    let sample_format = match (format, bits) {
        (1, 16) => RecordingSampleFormat::Pcm16,
        (3, 32) => RecordingSampleFormat::Float32,
        _ => return None,
    };
    if !(1..=32).contains(&channels)
        || !(8_000..=384_000).contains(&sample_rate)
        || block_align != channels.checked_mul(bits / 8)?
    {
        return None;
    }
    Some((channels, sample_rate, sample_format, block_align))
}

/// Hirari's spool stores audio as its final chunk. A crash can leave the
/// payload ahead of the header, or stop mid-frame. The physical complete
/// frames are the recoverable extent; the original file is left intact.
fn canonical_recovery_audio(header: &[u8; 80], file_size: u64) -> Option<RecoveryAudio> {
    if &header[8..12] != b"WAVE"
        || !matches!(
            (&header[..4], &header[12..16]),
            (b"RIFF", b"JUNK") | (b"RF64", b"ds64")
        )
        || header[16..20] != 28u32.to_le_bytes()
        || &header[48..52] != b"fmt "
        || header[52..56] != 16u32.to_le_bytes()
        || &header[72..76] != b"data"
    {
        return None;
    }
    let (channels, sample_rate, sample_format, block_align) =
        recovery_format(header[56..72].try_into().ok()?)?;
    let available = file_size.checked_sub(80)?;
    let data_bytes = available - available % u64::from(block_align);
    (data_bytes > 0).then_some(RecoveryAudio {
        channels,
        sample_rate,
        sample_format,
        block_align,
        data_offset: 80,
        data_bytes,
    })
}

/// Returns the channel count and data payload size for a supported RIFF/RF64 WAV.
pub fn recording_wav_metadata(bytes: &[u8]) -> Option<(u16, u64)> {
    let audio = read_recovery_metadata(&mut io::Cursor::new(bytes), bytes.len() as u64)?;
    Some((audio.channels, audio.data_bytes))
}

pub fn recording_wav_frame_bytes(bytes: &[u8]) -> Option<u16> {
    read_recovery_metadata(&mut io::Cursor::new(bytes), bytes.len() as u64)
        .map(|audio| audio.block_align)
}

/// Parses external/legacy WAV spools by seeking over chunks. Only headers
/// and format fields are read, even when the data payload spans gigabytes.
fn read_recovery_metadata(
    reader: &mut (impl Read + Seek),
    file_size: u64,
) -> Option<RecoveryAudio> {
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut header = [0; 12];
    reader.read_exact(&mut header).ok()?;
    let rf64 = &header[..4] == b"RF64";
    if (!rf64 && &header[..4] != b"RIFF") || &header[8..] != b"WAVE" {
        return None;
    }
    let mut offset = 12u64;
    let mut format = None;
    let mut data = None;
    let mut ds64_data_bytes = None;
    while offset.checked_add(8)? <= file_size {
        reader.seek(SeekFrom::Start(offset)).ok()?;
        let mut chunk = [0; 8];
        reader.read_exact(&mut chunk).ok()?;
        let id = &chunk[..4];
        let size = u32::from_le_bytes(chunk[4..].try_into().ok()?);
        let payload_start = offset + 8;
        let size = if rf64 && id == b"data" && size == u32::MAX {
            ds64_data_bytes?
        } else {
            u64::from(size)
        };
        offset = payload_start.checked_add(size)?.checked_add(size & 1)?;
        if offset > file_size {
            return None;
        }
        match id {
            b"ds64" if size >= 24 => {
                let mut lengths = [0; 16];
                reader.read_exact(&mut lengths).ok()?;
                ds64_data_bytes = Some(u64::from_le_bytes(lengths[8..].try_into().ok()?));
            }
            b"fmt " if size >= 16 => {
                let mut fmt = [0; 16];
                reader.read_exact(&mut fmt).ok()?;
                format = Some(recovery_format(&fmt)?);
            }
            b"data" => data = Some((payload_start, size)),
            _ => {}
        }
    }
    let (channels, sample_rate, sample_format, block_align) = format?;
    let (data_offset, data_bytes) = data?;
    if data_bytes == 0 || data_bytes % u64::from(block_align) != 0 {
        return None;
    }
    Some(RecoveryAudio {
        channels,
        sample_rate,
        sample_format,
        block_align,
        data_offset,
        data_bytes,
    })
}

fn open_recovery_audio(path: &Path) -> Result<(File, RecoveryAudio), RecordingStreamError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(RecordingStreamError::InvalidBlock);
    }
    file.try_lock_shared()
        .map_err(|_| RecordingStreamError::Io("recording spool is in use".to_owned()))?;
    let file_size = file.metadata()?.len();
    let mut header = [0; 80];
    let canonical = file
        .read_exact(&mut header)
        .is_ok()
        .then(|| canonical_recovery_audio(&header, file_size))
        .flatten();
    let audio = canonical
        .or_else(|| read_recovery_metadata(&mut file, file_size))
        .ok_or(RecordingStreamError::InvalidBlock)?;
    Ok((file, audio))
}

/// Publishes a finalized capture while retaining the original until import succeeds.
pub(crate) fn publish_recording_copy(
    source: &Path,
    destination: &Path,
) -> Result<(), RecordingStreamError> {
    match fs::hard_link(source, destination) {
        Ok(()) => {
            if let Err(error) = sync_parent_directory(destination) {
                let _ = fs::remove_file(destination);
                return Err(error.into());
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(error.into()),
        Err(_) => copy_recovered_recording(source, destination).map(|_| ()),
    }
}

pub(crate) fn copy_recovered_recording(
    source: &Path,
    destination: &Path,
) -> Result<u64, RecordingStreamError> {
    let (mut source, audio) = open_recovery_audio(source)?;
    source.seek(SeekFrom::Start(audio.data_offset))?;
    let mut output = StreamingRecordingWriter::create_with_format(
        destination,
        audio.sample_rate,
        audio.channels,
        audio.sample_format,
    )?;
    let copied = io::copy(&mut source.take(audio.data_bytes), &mut output.file)?;
    if copied != audio.data_bytes {
        return Err(RecordingStreamError::InvalidBlock);
    }
    let frames = copied / u64::from(audio.block_align);
    output.frames = frames;
    output.finalize()?;
    Ok(frames)
}

impl StreamingRecordingWriter {
    pub(crate) fn preserve_partial_spool(&mut self) {
        self.preserve_spool_on_drop = true;
    }

    pub fn create(
        path: impl AsRef<Path>,
        sample_rate: u32,
        channels: u16,
    ) -> Result<Self, RecordingStreamError> {
        Self::create_with_format(path, sample_rate, channels, RecordingSampleFormat::Pcm16)
    }

    pub fn create_float32(
        path: impl AsRef<Path>,
        sample_rate: u32,
        channels: u16,
    ) -> Result<Self, RecordingStreamError> {
        Self::create_with_format(path, sample_rate, channels, RecordingSampleFormat::Float32)
    }

    fn create_with_format(
        path: impl AsRef<Path>,
        sample_rate: u32,
        channels: u16,
        sample_format: RecordingSampleFormat,
    ) -> Result<Self, RecordingStreamError> {
        // The shared supported range (8_000..=384_000 Hz): the preview
        // recorder feeding this writer and the downstream spool header
        // checks admit only that range, so a spool written below it could
        // never be imported.
        if !(8_000..=384_000).contains(&sample_rate) {
            return Err(RecordingStreamError::InvalidSampleRate);
        }
        if !(1..=32).contains(&channels) {
            return Err(RecordingStreamError::InvalidChannelCount);
        }
        let final_path = path.as_ref().to_path_buf();
        if final_path.as_os_str().is_empty() || final_path.extension().is_none() {
            return Err(RecordingStreamError::Io("recording path is invalid".into()));
        }
        // `parent_or_dot`: a bare relative file name must create_dir_all(".")
        // — which is a no-op — instead of "", which fails with ENOENT.
        fs::create_dir_all(crate::support_parent_dir::parent_or_dot(&final_path))?;
        let mut temp_path = final_path.clone();
        let extension = temp_path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("wav");
        temp_path.set_extension(format!("{extension}.part"));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .read(true)
            .open(&temp_path)?;
        let initialized = file
            .try_lock()
            .map_err(|error| RecordingStreamError::Io(error.to_string()))
            .and_then(|()| {
                write_header_for_format(&mut file, sample_rate, channels, 0, sample_format)
            });
        if let Err(error) = initialized {
            drop(file);
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
        Ok(Self {
            file,
            temp_path,
            final_path,
            sample_rate,
            channels,
            sample_format,
            frames: 0,
            finalized: false,
            preserve_spool_on_drop: false,
            sample_scratch: Vec::new(),
        })
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn append_interleaved(&mut self, samples: &[f32]) -> Result<(), RecordingStreamError> {
        if samples.is_empty() {
            return Ok(());
        }
        if !samples.len().is_multiple_of(self.channels as usize) {
            return Err(RecordingStreamError::InvalidBlock);
        }
        if samples.iter().any(|sample| !sample.is_finite()) {
            return Err(RecordingStreamError::NonFiniteSample);
        }
        let frame_count = samples.len() / self.channels as usize;
        let next_frames = self
            .frames
            .checked_add(frame_count as u64)
            .ok_or(RecordingStreamError::FileTooLarge)?;
        let bytes_per_sample = match self.sample_format {
            RecordingSampleFormat::Pcm16 => 2usize,
            RecordingSampleFormat::Float32 => 4usize,
        };
        let data_bytes = next_frames
            .checked_mul(self.channels as u64)
            .and_then(|value| value.checked_mul(bytes_per_sample as u64))
            .ok_or(RecordingStreamError::FileTooLarge)?;
        self.sample_scratch.clear();
        self.sample_scratch
            .reserve(samples.len() * bytes_per_sample);
        for sample in samples {
            match self.sample_format {
                RecordingSampleFormat::Pcm16 => {
                    let value = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
                    self.sample_scratch.extend_from_slice(&value.to_le_bytes());
                }
                RecordingSampleFormat::Float32 => {
                    self.sample_scratch.extend_from_slice(&sample.to_le_bytes());
                }
            }
        }
        self.file.write_all(&self.sample_scratch)?;
        self.frames = next_frames;
        // Keep the spool recoverable even if the process dies before
        // finalize. The reserved ds64/JUNK area lets the same header become
        // RF64 when the data crosses the RIFF 4 GiB limit.
        write_header_for_format(
            &mut self.file,
            self.sample_rate,
            self.channels,
            data_bytes,
            self.sample_format,
        )?;
        self.file.seek(SeekFrom::End(0))?;
        Ok(())
    }

    /// Appends already-quantized little-endian PCM16 without decoding and
    /// re-quantizing it. This is used when splitting an interleaved capture
    /// into per-track channel files so each output preserves the source bits.
    pub fn append_pcm16_interleaved(&mut self, samples: &[u8]) -> Result<(), RecordingStreamError> {
        if self.sample_format != RecordingSampleFormat::Pcm16 {
            return Err(RecordingStreamError::InvalidBlock);
        }
        let frame_bytes = self.channels as usize * 2;
        if samples.is_empty() {
            return Ok(());
        }
        if !samples.len().is_multiple_of(frame_bytes) {
            return Err(RecordingStreamError::InvalidBlock);
        }
        let frames = (samples.len() / frame_bytes) as u64;
        let next_frames = self
            .frames
            .checked_add(frames)
            .ok_or(RecordingStreamError::FileTooLarge)?;
        let data_bytes = next_frames
            .checked_mul(frame_bytes as u64)
            .ok_or(RecordingStreamError::FileTooLarge)?;
        self.file.write_all(samples)?;
        self.frames = next_frames;
        write_header_for_format(
            &mut self.file,
            self.sample_rate,
            self.channels,
            data_bytes,
            self.sample_format,
        )?;
        self.file.seek(SeekFrom::End(0))?;
        Ok(())
    }

    pub fn append_float32_interleaved(
        &mut self,
        samples: &[u8],
    ) -> Result<(), RecordingStreamError> {
        if self.sample_format != RecordingSampleFormat::Float32 {
            return Err(RecordingStreamError::InvalidBlock);
        }
        let frame_bytes = self.channels as usize * 4;
        if samples.is_empty() {
            return Ok(());
        }
        if !samples.len().is_multiple_of(frame_bytes) {
            return Err(RecordingStreamError::InvalidBlock);
        }
        let frames = (samples.len() / frame_bytes) as u64;
        let next_frames = self
            .frames
            .checked_add(frames)
            .ok_or(RecordingStreamError::FileTooLarge)?;
        let data_bytes = next_frames
            .checked_mul(frame_bytes as u64)
            .ok_or(RecordingStreamError::FileTooLarge)?;
        self.file.write_all(samples)?;
        self.frames = next_frames;
        write_header_for_format(
            &mut self.file,
            self.sample_rate,
            self.channels,
            data_bytes,
            self.sample_format,
        )?;
        self.file.seek(SeekFrom::End(0))?;
        Ok(())
    }

    pub fn finalize(mut self) -> Result<PathBuf, RecordingStreamError> {
        // Once finalization has started, retain the spool if publication fails
        // so a caller can retry or recover the recorded audio.
        self.preserve_spool_on_drop = true;
        // Never let a late recording worker overwrite a newer take that was
        // published to the same destination after cancellation/retry.
        if self.final_path.exists() {
            return Err(RecordingStreamError::Io(
                "recording destination already exists".into(),
            ));
        }
        let data_bytes = self
            .frames
            .checked_mul(self.channels as u64)
            .and_then(|value| {
                value.checked_mul(match self.sample_format {
                    RecordingSampleFormat::Pcm16 => 2,
                    RecordingSampleFormat::Float32 => 4,
                })
            })
            .ok_or(RecordingStreamError::FileTooLarge)?;
        write_header_for_format(
            &mut self.file,
            self.sample_rate,
            self.channels,
            data_bytes,
            self.sample_format,
        )?;
        self.file.sync_all()?;
        publish_recording_without_replace(&self.temp_path, &self.final_path)?;
        sync_parent_directory(&self.final_path)?;
        self.finalized = true;
        Ok(self.final_path.clone())
    }
}

/// Publish a completed take without allowing a late recorder to replace a
/// newer take.  `rename` is atomic but replaces an existing destination on
/// Unix, so it is not sufficient after a check-then-publish race.  A hard
/// link creates the destination with no-replace semantics on the same file
/// system; removing the temporary name then completes the publication.
#[cfg(unix)]
fn publish_recording_without_replace(source: &Path, destination: &Path) -> io::Result<()> {
    fs::hard_link(source, destination)?;
    fs::remove_file(source)
}

#[cfg(not(unix))]
fn publish_recording_without_replace(source: &Path, destination: &Path) -> io::Result<()> {
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "recording destination already exists",
        ));
    }
    fs::rename(source, destination)
}

#[cfg(unix)]
fn sync_parent_directory(path: &Path) -> io::Result<()> {
    let parent = crate::support_parent_dir::parent_or_dot(path);
    File::open(parent)?.sync_all()
}

#[cfg(not(unix))]
fn sync_parent_directory(_path: &Path) -> io::Result<()> {
    Ok(())
}

impl Drop for StreamingRecordingWriter {
    fn drop(&mut self) {
        if !self.finalized && !self.preserve_spool_on_drop {
            let _ = fs::remove_file(&self.temp_path);
        }
    }
}

#[cfg(test)]
fn write_header(
    file: &mut File,
    sample_rate: u32,
    channels: u16,
    data_bytes: u64,
) -> Result<(), RecordingStreamError> {
    write_header_for_format(
        file,
        sample_rate,
        channels,
        data_bytes,
        RecordingSampleFormat::Pcm16,
    )
}

fn write_header_for_format(
    file: &mut File,
    sample_rate: u32,
    channels: u16,
    data_bytes: u64,
    sample_format: RecordingSampleFormat,
) -> Result<(), RecordingStreamError> {
    // Reserve a 28-byte JUNK/ds64 payload in both forms. This keeps the fmt
    // and data offsets stable while allowing a RIFF spool to be promoted to
    // RF64 at finalization.
    let riff_size = 72u64
        .checked_add(data_bytes)
        .ok_or(RecordingStreamError::FileTooLarge)?;
    let (format, bytes_per_sample, bits_per_sample) = match sample_format {
        RecordingSampleFormat::Pcm16 => (1u16, 2u32, 16u16),
        RecordingSampleFormat::Float32 => (3u16, 4u32, 32u16),
    };
    let byte_rate = sample_rate
        .checked_mul(channels as u32)
        .and_then(|value| value.checked_mul(bytes_per_sample))
        .ok_or(RecordingStreamError::FileTooLarge)?;
    let block_align = channels * bytes_per_sample as u16;
    file.seek(SeekFrom::Start(0))?;
    let use_rf64 = riff_size > u32::MAX as u64;
    file.write_all(if use_rf64 { b"RF64" } else { b"RIFF" })?;
    file.write_all(&(if use_rf64 { u32::MAX } else { riff_size as u32 }).to_le_bytes())?;
    file.write_all(b"WAVEfmt ")?;
    // The combined write above is intentionally followed by a seek: the
    // extended metadata lives between WAVE and fmt.
    file.seek(SeekFrom::Start(12))?;
    file.write_all(if use_rf64 { b"ds64" } else { b"JUNK" })?;
    file.write_all(&28u32.to_le_bytes())?;
    file.write_all(&riff_size.to_le_bytes())?;
    file.write_all(&data_bytes.to_le_bytes())?;
    let sample_count = data_bytes / u64::from(block_align);
    file.write_all(&sample_count.to_le_bytes())?;
    file.write_all(&0u32.to_le_bytes())?;
    file.seek(SeekFrom::Start(48))?;
    file.write_all(b"fmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&format.to_le_bytes())?;
    file.write_all(&channels.to_le_bytes())?;
    file.write_all(&sample_rate.to_le_bytes())?;
    file.write_all(&byte_rate.to_le_bytes())?;
    file.write_all(&block_align.to_le_bytes())?;
    file.write_all(&bits_per_sample.to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(
        &(if use_rf64 {
            u32::MAX
        } else {
            data_bytes as u32
        })
        .to_le_bytes(),
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "recording_stream_tests.rs"]
mod tests;
