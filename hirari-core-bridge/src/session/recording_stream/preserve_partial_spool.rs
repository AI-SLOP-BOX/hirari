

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
#[path = "../recording_stream_tests.rs"]
mod tests;
