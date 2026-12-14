/// Writes a WAVE64 IEEE-float file. WAVE64 uses 64-bit chunk sizes and is the
/// export path for files that exceed RF64's practical interoperability limits.
/// The GUID/chunk layout is intentionally explicit so it is not confused with
/// RIFF's four-byte identifiers.
pub fn write_wave64_float32(
    path: &Path,
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
) -> Result<(), WavExportError> {
    if path.as_os_str().is_empty() || samples.is_empty() {
        return Err(if samples.is_empty() {
            WavExportError::EmptyBuffer
        } else {
            WavExportError::InvalidPath
        });
    }
    if !(8_000..=384_000).contains(&sample_rate) {
        return Err(WavExportError::InvalidSampleRate);
    }
    if !(1..=32).contains(&channels) {
        return Err(WavExportError::InvalidChannelCount);
    }
    if !samples.len().is_multiple_of(channels as usize) {
        return Err(WavExportError::IncompleteFrame);
    }
    if samples.iter().any(|sample| !sample.is_finite()) {
        return Err(WavExportError::NonFiniteSample);
    }
    let _output_lock = OutputPublicationLock::acquire(path)?;
    const RIFF_GUID: [u8; 16] = [
        0x52, 0x49, 0x46, 0x46, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1, 0x00,
        0x00,
    ];
    const WAVE_GUID: [u8; 16] = [
        0x57, 0x41, 0x56, 0x45, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1, 0x00,
        0x00,
    ];
    const FMT_GUID: [u8; 16] = [
        0x66, 0x6d, 0x74, 0x20, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1, 0x00,
        0x00,
    ];
    const DATA_GUID: [u8; 16] = [
        0x64, 0x61, 0x74, 0x61, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1, 0x00,
        0x00,
    ];
    let payload_bytes = samples
        .len()
        .checked_mul(4)
        .ok_or(WavExportError::FileTooLarge)? as u64;
    // The declared chunk size excludes the 8-byte alignment padding
    // (Sony WAVE64 spec: chunk size fields do not include padding);
    // the padding is still written and counted in the outer RIFF
    // size. Readers take the payload from the declared size, so
    // counting the padding here would append a phantom zero sample
    // (mono) or a partial frame (odd channel counts) on read-back.
    let data_chunk_size =
        24u64.checked_add(payload_bytes).ok_or(WavExportError::FileTooLarge)?;
    let data_chunk = data_chunk_size
        .checked_add((8 - (data_chunk_size % 8)) % 8)
        .ok_or(WavExportError::FileTooLarge)?;
    let file_size = 40u64
        .checked_add(40)
        .and_then(|v| v.checked_add(data_chunk))
        .ok_or(WavExportError::FileTooLarge)?;
    let temp_path = path.with_extension(format!(
        "wave64.tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| WavExportError::Io(error.to_string()))?
            .as_nanos()
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp_path)
            .map_err(|error| WavExportError::Io(error.to_string()))?;
        file.write_all(&RIFF_GUID).map_err(io_error)?;
        file.write_all(&file_size.to_le_bytes()).map_err(io_error)?;
        file.write_all(&WAVE_GUID).map_err(io_error)?;
        file.write_all(&FMT_GUID).map_err(io_error)?;
        file.write_all(&40u64.to_le_bytes()).map_err(io_error)?;
        file.write_all(&3u16.to_le_bytes()).map_err(io_error)?;
        file.write_all(&channels.to_le_bytes()).map_err(io_error)?;
        file.write_all(&sample_rate.to_le_bytes())
            .map_err(io_error)?;
        let byte_rate = sample_rate
            .checked_mul(channels as u32)
            .and_then(|v| v.checked_mul(4))
            .ok_or(WavExportError::FileTooLarge)?;
        file.write_all(&byte_rate.to_le_bytes()).map_err(io_error)?;
        file.write_all(&(channels * 4).to_le_bytes())
            .map_err(io_error)?;
        file.write_all(&32u16.to_le_bytes()).map_err(io_error)?;
        file.write_all(&DATA_GUID).map_err(io_error)?;
        file.write_all(&data_chunk_size.to_le_bytes())
            .map_err(io_error)?;
        for sample in samples {
            file.write_all(&sample.to_le_bytes()).map_err(io_error)?;
        }
        let padding = ((8 - (payload_bytes % 8)) % 8) as usize;
        if padding != 0 {
            file.write_all(&[0u8; 7][..padding]).map_err(io_error)?;
        }
        file.sync_all().map_err(io_error)?;
        fs::rename(&temp_path, path)
            .map_err(io_error)
            .and_then(|()| sync_parent_directory(path).map_err(io_error))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

/// Reads the bounded WAVE64 float32 subset emitted by `write_wave64_float32`.
/// Unknown chunks are skipped using their 64-bit, 8-byte-aligned sizes.
pub fn read_wave64_float32(path: &Path) -> Result<(u32, u16, Vec<f32>), WavExportError> {
    const RIFF_GUID: [u8; 16] = [
        0x52, 0x49, 0x46, 0x46, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1, 0x00,
        0x00,
    ];
    const WAVE_GUID: [u8; 16] = [
        0x57, 0x41, 0x56, 0x45, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1, 0x00,
        0x00,
    ];
    const FMT_GUID: [u8; 16] = [
        0x66, 0x6d, 0x74, 0x20, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1, 0x00,
        0x00,
    ];
    const DATA_GUID: [u8; 16] = [
        0x64, 0x61, 0x74, 0x61, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1, 0x00,
        0x00,
    ];
    // Refuse pathological/sparse inputs before allocating a buffer for them.
    // The bounded reader is intended for files produced by Hirari, not arbitrary
    // multi-gigabyte containers.
    const MAX_WAVE64_BYTES: u64 = 512 * 1024 * 1024;
    let file_size = fs::metadata(path)
        .map_err(|error| WavExportError::Io(error.to_string()))?
        .len();
    if file_size > MAX_WAVE64_BYTES {
        return Err(WavExportError::FileTooLarge);
    }
    let bytes = fs::read(path).map_err(|error| WavExportError::Io(error.to_string()))?;
    if bytes.len() < 40 || bytes[0..16] != RIFF_GUID || bytes[24..40] != WAVE_GUID {
        return Err(WavExportError::UnsupportedFormat);
    }
    let declared = u64::from_le_bytes(
        bytes[16..24]
            .try_into()
            .map_err(|_| WavExportError::UnsupportedFormat)?,
    );
    if declared != bytes.len() as u64 {
        return Err(WavExportError::FileTooLarge);
    }
    let mut pos = 40usize;
    let mut format = None;
    let mut data = None;
    while pos < bytes.len() {
        if bytes.len() - pos < 24 {
            return Err(WavExportError::UnsupportedFormat);
        }
        let guid: [u8; 16] = bytes[pos..pos + 16]
            .try_into()
            .map_err(|_| WavExportError::UnsupportedFormat)?;
        let size = u64::from_le_bytes(
            bytes[pos + 16..pos + 24]
                .try_into()
                .map_err(|_| WavExportError::UnsupportedFormat)?,
        );
        if size < 24 || size > (bytes.len() - pos) as u64 {
            return Err(WavExportError::UnsupportedFormat);
        }
        let payload_len = usize::try_from(size - 24).map_err(|_| WavExportError::FileTooLarge)?;
        let payload_start = pos + 24;
        let payload_end = payload_start + payload_len;
        if guid == FMT_GUID {
            if payload_len < 16
                || u16::from_le_bytes([bytes[payload_start], bytes[payload_start + 1]]) != 3
            {
                return Err(WavExportError::UnsupportedFormat);
            }
            let channels = u16::from_le_bytes([bytes[payload_start + 2], bytes[payload_start + 3]]);
            let rate = u32::from_le_bytes(
                bytes[payload_start + 4..payload_start + 8]
                    .try_into()
                    .map_err(|_| WavExportError::UnsupportedFormat)?,
            );
            let bits = u16::from_le_bytes([bytes[payload_start + 14], bytes[payload_start + 15]]);
            if channels == 0 || channels > 32 || !(8_000..=384_000).contains(&rate) || bits != 32 {
                return Err(WavExportError::UnsupportedFormat);
            }
            format = Some((rate, channels));
        } else if guid == DATA_GUID {
            data = Some(payload_start..payload_end);
        }
        let aligned = (size + 7) & !7;
        pos = pos
            .checked_add(usize::try_from(aligned).map_err(|_| WavExportError::FileTooLarge)?)
            .ok_or(WavExportError::FileTooLarge)?;
    }
    let (sample_rate, channels) = format.ok_or(WavExportError::UnsupportedFormat)?;
    let data_range = data.ok_or(WavExportError::UnsupportedFormat)?;
    let payload = bytes
        .get(data_range)
        .ok_or(WavExportError::UnsupportedFormat)?;
    if payload.len() % 4 != 0 || !(payload.len() / 4).is_multiple_of(channels as usize) {
        return Err(WavExportError::IncompleteFrame);
    }
    let mut samples = Vec::with_capacity(payload.len() / 4);
    for chunk in payload.as_chunks::<4>().0 {
        let value = f32::from_le_bytes(*chunk);
        if !value.is_finite() {
            return Err(WavExportError::NonFiniteSample);
        }
        samples.push(value);
    }
    Ok((sample_rate, channels, samples))
}

#[repr(C)]
pub struct Wave64DecodedOwned {
    pub sample_rate: u32,
    pub channels: u16,
    pub bit_depth: u16,
    pub frames: u64,
    pub samples: *mut f32,
    pub sample_count: usize,
    pub error: *mut u8,
    pub error_size: usize,
}

#[no_mangle]
pub unsafe extern "C" fn hirari_wave64_decode(
    path: *const std::ffi::c_char,
    path_size: usize,
    output: *mut Wave64DecodedOwned,
) -> u8 {
    if path.is_null() || path_size == 0 || path_size > 1024 * 1024 || output.is_null() {
        return 0;
    }
    *output = Wave64DecodedOwned {
        sample_rate: 0,
        channels: 0,
        bit_depth: 0,
        frames: 0,
        samples: std::ptr::null_mut(),
        sample_count: 0,
        error: std::ptr::null_mut(),
        error_size: 0,
    };
    let path_bytes = std::slice::from_raw_parts(path.cast::<u8>(), path_size);
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStrExt;
        Path::new(std::ffi::OsStr::from_bytes(path_bytes))
    };
    #[cfg(not(unix))]
    let path = {
        let Ok(path) = std::str::from_utf8(path_bytes) else {
            return 0;
        };
        Path::new(path)
    };
    match read_wave64_float32(path) {
        Ok((sample_rate, channels, samples)) => {
            let frames = (samples.len() / channels as usize) as u64;
            let samples = samples.into_boxed_slice();
            let sample_count = samples.len();
            (*output).sample_rate = sample_rate;
            (*output).channels = channels;
            (*output).bit_depth = 32;
            (*output).frames = frames;
            (*output).sample_count = sample_count;
            (*output).samples = Box::into_raw(samples) as *mut f32;
            1
        }
        Err(error) => {
            // `WavExportError` is a plain enum, so Debug on it yields
            // `Io("...")` with an escaped inner string. That double-escaping
            // made the native "No such file or directory" reason unreadable to
            // the diagnostic callers that surface this text verbatim.
            let message = match error {
                WavExportError::Io(detail) => detail,
                other => format!("{other:?}"),
            }
            .into_bytes()
            .into_boxed_slice();
            (*output).error_size = message.len();
            (*output).error = Box::into_raw(message) as *mut u8;
            0
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_wave64_decoded_free(output: *mut Wave64DecodedOwned) {
    if output.is_null() {
        return;
    }
    if !(*output).samples.is_null() {
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
            (*output).samples,
            (*output).sample_count,
        )));
    }
    if !(*output).error.is_null() {
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
            (*output).error,
            (*output).error_size,
        )));
    }
    *output = Wave64DecodedOwned {
        sample_rate: 0,
        channels: 0,
        bit_depth: 0,
        frames: 0,
        samples: std::ptr::null_mut(),
        sample_count: 0,
        error: std::ptr::null_mut(),
        error_size: 0,
    };
}

#[cfg(test)]
mod wave64_tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp_path(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "hirari-wave64-contract-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        path
    }

    #[test]
    fn multichannel_float32_round_trips() {
        let path = temp_path("multichannel.w64");
        let samples = [0.0_f32, -0.25, 0.75, 0.25, 0.5, -0.5];
        write_wave64_float32(&path, &samples, 48_000, 3).expect("write");
        let (rate, channels, restored) = read_wave64_float32(&path).expect("read");
        assert_eq!((rate, channels), (48_000, 3));
        assert_eq!(restored, samples);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn odd_payloads_round_trip_without_padding_samples() {
        // Payloads that are not 8-byte multiples carry alignment
        // padding on disk (mono 1 frame: 4 bytes + 4 pad; 3-channel
        // 1 frame: 12 + 4). The declared data chunk size excludes it,
        // so neither a phantom sample nor a partial frame comes back.
        for (name, channels, samples) in [
            ("mono1", 1u16, vec![0.5f32]),
            ("mono3", 1, vec![0.5, -0.25, 0.75]),
            ("tri1", 3, vec![0.5, -0.25, 0.75]),
        ] {
            let path = temp_path(name);
            write_wave64_float32(&path, &samples, 48_000, channels).expect("write");
            let (rate, restored_channels, restored) =
                read_wave64_float32(&path).expect("read");
            assert_eq!((rate, restored_channels), (48_000, channels), "{name}");
            assert_eq!(restored, samples, "{name}");
            // Data chunk: after the 40-byte RIFF header and the
            // 40-byte fmt chunk, its size field sits at offset 96.
            let bytes = fs::read(&path).expect("read bytes");
            let declared = u64::from_le_bytes(bytes[96..104].try_into().unwrap());
            assert_eq!(declared, 24 + samples.len() as u64 * 4, "{name}");
            let _ = fs::remove_file(path);
        }
    }

    #[test]
    fn oversized_sparse_files_are_refused_before_reading() {
        let path = temp_path("oversized.w64");
        let file = fs::File::create(&path).expect("create");
        file.set_len(512 * 1024 * 1024 + 2 * 1024 * 1024)
            .expect("sparse length");
        drop(file);
        assert!(matches!(
            read_wave64_float32(&path),
            Err(WavExportError::FileTooLarge)
        ));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn malformed_fmt_chunks_are_rejected() {
        let path = temp_path("malformed.w64");
        write_wave64_float32(&path, &[0.0_f32, 0.25, -0.25, 0.5], 48_000, 2).expect("write");
        let mut bytes = fs::read(&path).expect("read");
        assert!(bytes.len() >= 64);
        // The fmt chunk size must cover at least the 16-byte format payload.
        for byte in &mut bytes[56..64] {
            *byte = 0;
        }
        fs::write(&path, &bytes).expect("rewrite");
        assert!(read_wave64_float32(&path).is_err());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn missing_files_report_the_os_reason() {
        let path = temp_path("missing.w64");
        let error = read_wave64_float32(&path).expect_err("missing file");
        let WavExportError::Io(detail) = error else {
            panic!("expected io error");
        };
        assert!(detail.contains("No such file or directory"), "{detail}");
    }
}
