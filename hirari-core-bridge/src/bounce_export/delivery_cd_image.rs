//! Red Book CD raw PCM image writer (2352-byte LBA sectors) from a
//! 44.1 kHz stereo 16-bit PCM WAV file.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const CD_SECTOR_BYTES: u64 = 2352;
const CD_SAMPLE_RATE: u32 = 44_100;

fn cd_image_temp_sibling(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("image.bin");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    path.with_file_name(format!(".{name}.cd-{}-{stamp}.tmp", std::process::id()))
}

/// Writes a raw CD PCM image from a Red Book-compatible WAV (PCM, 16-bit,
/// stereo, 44.1 kHz). Samples are copied byte-for-byte into 2352-byte sectors
/// and the final sector is zero-padded. Returns `(sectors, image_bytes)`.
pub fn write_cd_raw_image_from_wav(
    wav_path: &Path,
    image_path: &Path,
) -> Result<(u64, u64), &'static str> {
    let mut input = File::open(wav_path).map_err(|_| "io_failed")?;
    let file_len = input.metadata().map_err(|_| "io_failed")?.len();
    if file_len < 12 {
        return Err("invalid_wav");
    }
    let mut header = [0u8; 12];
    input.read_exact(&mut header).map_err(|_| "io_failed")?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return Err("invalid_wav");
    }
    let mut fmt_ok = false;
    let mut data: Option<(u64, u64)> = None;
    let mut offset = 12u64;
    while offset + 8 <= file_len {
        input.seek(SeekFrom::Start(offset)).map_err(|_| "io_failed")?;
        let mut chunk_header = [0u8; 8];
        input.read_exact(&mut chunk_header).map_err(|_| "invalid_wav")?;
        let size =
            u32::from_le_bytes(chunk_header[4..8].try_into().unwrap_or([0; 4])) as u64;
        if size > file_len - offset - 8 {
            return Err("invalid_wav");
        }
        if &chunk_header[0..4] == b"fmt " {
            if size < 16 {
                return Err("invalid_wav");
            }
            let mut fmt = [0u8; 16];
            input.read_exact(&mut fmt).map_err(|_| "invalid_wav")?;
            let format_tag = u16::from_le_bytes([fmt[0], fmt[1]]);
            let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            let sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
            let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
            if format_tag != 1 || channels != 2 || bits != 16 {
                return Err("invalid_cd_format");
            }
            if sample_rate != CD_SAMPLE_RATE {
                return Err("invalid_cd_format");
            }
            fmt_ok = true;
        } else if &chunk_header[0..4] == b"data" {
            if size == 0 || size % 4 != 0 {
                return Err("invalid_wav");
            }
            data = Some((offset + 8, size));
        }
        offset += 8 + size + (size % 2);
    }
    if !fmt_ok {
        return Err("invalid_wav");
    }
    let Some((data_offset, data_size)) = data else {
        return Err("invalid_wav");
    };
    let sectors = data_size.div_ceil(CD_SECTOR_BYTES);
    let image_bytes = sectors
        .checked_mul(CD_SECTOR_BYTES)
        .ok_or("io_failed")?;
    let temp = cd_image_temp_sibling(image_path);
    let write_result = (|| -> io::Result<()> {
        let mut out = OpenOptions::new().write(true).create_new(true).open(&temp)?;
        input.seek(SeekFrom::Start(data_offset))?;
        let mut remaining = data_size;
        let mut buffer = [0u8; 16_384];
        while remaining > 0 {
            let chunk = remaining.min(buffer.len() as u64) as usize;
            input.read_exact(&mut buffer[..chunk])?;
            out.write_all(&buffer[..chunk])?;
            remaining -= chunk as u64;
        }
        let padding = image_bytes - data_size;
        if padding > 0 {
            out.write_all(&vec![0u8; padding as usize])?;
        }
        out.sync_all()?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temp);
        return Err("io_failed");
    }
    if fs::rename(&temp, image_path).is_err() {
        let _ = fs::remove_file(&temp);
        return Err("io_failed");
    }
    Ok((sectors, image_bytes))
}
