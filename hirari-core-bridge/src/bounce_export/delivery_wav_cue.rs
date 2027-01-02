//! RIFF WAVE cue-point and adtl label chunk embedding/reading for ranged
//! project markers.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MAX_CUE_MARKERS: usize = 999;

fn cue_chunk(id: &[u8; 4], payload: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
}

fn cue_temp_sibling(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("master.wav");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    path.with_file_name(format!(".{name}.cue-{}-{stamp}.tmp", std::process::id()))
}

fn cue_clean_label(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .filter(|character| !character.is_control())
        .take(128)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Marker".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn build_cue_marker_chunks(markers: &[(u32, String, u32)]) -> Option<(Vec<u8>, Vec<u8>)> {
    if markers.is_empty() || markers.len() > MAX_CUE_MARKERS {
        return None;
    }
    let mut cue = Vec::with_capacity(4 + markers.len() * 24);
    cue.extend_from_slice(&(markers.len() as u32).to_le_bytes());
    let mut adtl = Vec::new();
    adtl.extend_from_slice(b"adtl");
    for (id, label, sample_offset) in markers {
        cue.extend_from_slice(&id.to_le_bytes());
        cue.extend_from_slice(&0u32.to_le_bytes());
        cue.extend_from_slice(b"data");
        cue.extend_from_slice(&0u32.to_le_bytes());
        cue.extend_from_slice(&0u32.to_le_bytes());
        cue.extend_from_slice(&sample_offset.to_le_bytes());
        let mut labl = Vec::new();
        labl.extend_from_slice(&id.to_le_bytes());
        let bytes = cue_clean_label(label);
        labl.extend_from_slice(bytes.as_bytes());
        labl.push(0);
        cue_chunk(b"labl", &labl, &mut adtl);
    }
    Some((cue, adtl))
}

struct WavLayout {
    file_len: u64,
    data_chunk_start: Option<usize>,
    kept: Vec<(u64, u64)>,
    frames_hint: Option<u64>,
}

fn scan_wav_layout(path: &Path) -> Result<WavLayout, &'static str> {
    let mut input = File::open(path).map_err(|_| "io_failed")?;
    let file_len = input.metadata().map_err(|_| "io_failed")?.len();
    if file_len < 12 {
        return Err("invalid_wav");
    }
    let mut header = [0u8; 12];
    input.read_exact(&mut header).map_err(|_| "io_failed")?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return Err("invalid_wav");
    }
    let mut kept = Vec::new();
    let mut data_chunk_start = None;
    let mut frames_hint = None;
    let mut offset = 12u64;
    while offset + 8 <= file_len {
        input.seek(SeekFrom::Start(offset)).map_err(|_| "io_failed")?;
        let mut chunk_header = [0u8; 8];
        input.read_exact(&mut chunk_header).map_err(|_| "invalid_wav")?;
        let size = u32::from_le_bytes(chunk_header[4..8].try_into().unwrap_or([0; 4])) as u64;
        if size > file_len - offset - 8 {
            return Err("invalid_wav");
        }
        let total = 8 + size + (size % 2);
        if total > file_len - offset {
            return Err("invalid_wav");
        }
        let id = &chunk_header[0..4];
        if id == b"cue " {
            offset += total;
            continue;
        }
        if id == b"LIST" && size >= 4 {
            input.seek(SeekFrom::Start(offset + 8)).map_err(|_| "io_failed")?;
            let mut list_type = [0u8; 4];
            input.read_exact(&mut list_type).map_err(|_| "invalid_wav")?;
            if &list_type == b"adtl" {
                offset += total;
                continue;
            }
        }
        if id == b"data" && data_chunk_start.is_none() {
            data_chunk_start = Some(kept.len());
            frames_hint = Some(size);
        }
        kept.push((offset, total));
        offset += total;
    }
    Ok(WavLayout {
        file_len,
        data_chunk_start,
        kept,
        frames_hint,
    })
}

/// Replaces any existing `cue ` / `LIST adtl` chunks in a RIFF/WAVE file with
/// cue points and labels built from `(id, label, sample_offset)` markers.
/// Preserves all other chunks (including `data`, `bext` and `iXML`)
/// byte-for-byte and publishes atomically through a sibling temporary file.
pub fn embed_wav_cue_markers(
    path: &Path,
    markers: &[(u32, String, u32)],
) -> Result<u64, &'static str> {
    let Some((cue_payload, adtl_payload)) = build_cue_marker_chunks(markers) else {
        return Err("invalid_cue_markers");
    };
    let layout = scan_wav_layout(path)?;
    if let Some(frames) = layout.frames_hint {
        if markers.iter().any(|(_, _, offset)| u64::from(*offset) > frames) {
            return Err("invalid_marker_position");
        }
    }
    let mut input = File::open(path).map_err(|_| "io_failed")?;
    let mut inserted = Vec::new();
    cue_chunk(b"cue ", &cue_payload, &mut inserted);
    cue_chunk(b"LIST", &adtl_payload, &mut inserted);
    let kept_bytes: u64 = layout.kept.iter().map(|(_, total)| *total).sum();
    let new_data_len = 12u64
        .checked_add(kept_bytes)
        .and_then(|len| len.checked_add(inserted.len() as u64))
        .and_then(|len| len.checked_sub(8))
        .and_then(|len| u32::try_from(len).ok())
        .ok_or("wav_too_large")?;
    let insert_index = layout.data_chunk_start.unwrap_or(layout.kept.len());
    let temp = cue_temp_sibling(path);
    let write_result = (|| -> io::Result<()> {
        let mut out = OpenOptions::new().write(true).create_new(true).open(&temp)?;
        out.write_all(b"RIFF")?;
        out.write_all(&new_data_len.to_le_bytes())?;
        out.write_all(b"WAVE")?;
        for (index, (start, total)) in layout.kept.iter().enumerate() {
            if index == insert_index {
                out.write_all(&inserted)?;
            }
            input.seek(SeekFrom::Start(*start))?;
            let copied = {
                let mut limited = (&mut input).take(*total);
                io::copy(&mut limited, &mut out)?
            };
            if copied != *total {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "short wav chunk",
                ));
            }
        }
        if insert_index >= layout.kept.len() {
            out.write_all(&inserted)?;
        }
        out.sync_all()?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temp);
        return Err("io_failed");
    }
    if fs::rename(&temp, path).is_err() {
        let _ = fs::remove_file(&temp);
        return Err("io_failed");
    }
    Ok(u64::from(new_data_len) + 8)
}

#[derive(Clone, Debug, PartialEq)]
pub struct WavCueMarker {
    pub id: u32,
    pub label: String,
    pub sample_offset: u32,
}

fn find_chunk_bytes(path: &Path, wanted: &[u8; 4]) -> Result<Option<Vec<u8>>, &'static str> {
    let mut input = File::open(path).map_err(|_| "io_failed")?;
    let file_len = input.metadata().map_err(|_| "io_failed")?.len();
    if file_len < 12 {
        return Err("invalid_wav");
    }
    let mut header = [0u8; 12];
    input.read_exact(&mut header).map_err(|_| "io_failed")?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return Err("invalid_wav");
    }
    let mut offset = 12u64;
    while offset + 8 <= file_len {
        input.seek(SeekFrom::Start(offset)).map_err(|_| "io_failed")?;
        let mut chunk_header = [0u8; 8];
        input.read_exact(&mut chunk_header).map_err(|_| "invalid_wav")?;
        let size = u32::from_le_bytes(chunk_header[4..8].try_into().unwrap_or([0; 4])) as u64;
        if size > file_len - offset - 8 {
            return Err("invalid_wav");
        }
        if &chunk_header[0..4] == wanted {
            if size > 64 * 1024 * 1024 {
                return Err("metadata_too_large");
            }
            let mut payload = vec![0u8; size as usize];
            input.read_exact(&mut payload).map_err(|_| "invalid_wav")?;
            return Ok(Some(payload));
        }
        offset += 8 + size + (size % 2);
    }
    Ok(None)
}

fn find_adtl_list(path: &Path) -> Result<Option<Vec<u8>>, &'static str> {
    let mut input = File::open(path).map_err(|_| "io_failed")?;
    let file_len = input.metadata().map_err(|_| "io_failed")?.len();
    if file_len < 12 {
        return Err("invalid_wav");
    }
    let mut header = [0u8; 12];
    input.read_exact(&mut header).map_err(|_| "io_failed")?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return Err("invalid_wav");
    }
    let mut offset = 12u64;
    while offset + 8 <= file_len {
        input.seek(SeekFrom::Start(offset)).map_err(|_| "io_failed")?;
        let mut chunk_header = [0u8; 8];
        input.read_exact(&mut chunk_header).map_err(|_| "invalid_wav")?;
        let size = u32::from_le_bytes(chunk_header[4..8].try_into().unwrap_or([0; 4])) as u64;
        if size > file_len - offset - 8 {
            return Err("invalid_wav");
        }
        if &chunk_header[0..4] == b"LIST" && size >= 4 && size <= 64 * 1024 * 1024 {
            let mut list_type = [0u8; 4];
            input.read_exact(&mut list_type).map_err(|_| "invalid_wav")?;
            if &list_type == b"adtl" {
                let mut payload = vec![0u8; size as usize];
                payload[0..4].copy_from_slice(b"adtl");
                input
                    .read_exact(&mut payload[4..])
                    .map_err(|_| "invalid_wav")?;
                return Ok(Some(payload));
            }
        }
        offset += 8 + size + (size % 2);
    }
    Ok(None)
}

fn parse_adtl_labels(payload: &[u8]) -> std::collections::BTreeMap<u32, String> {
    let mut labels = std::collections::BTreeMap::new();
    if payload.len() < 4 || &payload[0..4] != b"adtl" {
        return labels;
    }
    let mut offset = 4usize;
    while offset + 8 <= payload.len() {
        let id = &payload[offset..offset + 4];
        let size =
            u32::from_le_bytes(payload[offset + 4..offset + 8].try_into().unwrap_or([0; 4]))
                as usize;
        let start = offset + 8;
        let end = start.saturating_add(size).min(payload.len());
        if id == b"labl" && end >= start + 4 {
            let cue_id =
                u32::from_le_bytes(payload[start..start + 4].try_into().unwrap_or([0; 4]));
            let text_end = payload[start + 4..end]
                .iter()
                .position(|byte| *byte == 0)
                .map_or(end, |index| start + 4 + index);
            let label = String::from_utf8_lossy(&payload[start + 4..text_end]).into_owned();
            labels.insert(cue_id, label);
        }
        offset = end + (size % 2);
    }
    labels
}

/// Reads WAVE `cue ` points and their `LIST adtl` labels back from a file.
/// Files without a cue chunk return an empty list.
pub fn read_wav_cue_markers(path: &Path) -> Result<Vec<WavCueMarker>, &'static str> {
    let Some(cue) = find_chunk_bytes(path, b"cue ")? else {
        return Ok(Vec::new());
    };
    if cue.len() < 4 {
        return Err("invalid_wav_cue");
    }
    let count = u32::from_le_bytes(cue[0..4].try_into().map_err(|_| "invalid_wav_cue")?) as usize;
    if count > MAX_CUE_MARKERS || cue.len() < 4 + count * 24 {
        return Err("invalid_wav_cue");
    }
    let labels = find_adtl_list(path)?
        .map(|payload| parse_adtl_labels(&payload))
        .unwrap_or_default();
    let mut markers = Vec::with_capacity(count);
    for index in 0..count {
        let base = 4 + index * 24;
        let id = u32::from_le_bytes(
            cue[base..base + 4]
                .try_into()
                .map_err(|_| "invalid_wav_cue")?,
        );
        let sample_offset = u32::from_le_bytes(
            cue[base + 20..base + 24]
                .try_into()
                .map_err(|_| "invalid_wav_cue")?,
        );
        let label = labels.get(&id).cloned().unwrap_or_default();
        markers.push(WavCueMarker {
            id,
            label,
            sample_offset,
        });
    }
    Ok(markers)
}
