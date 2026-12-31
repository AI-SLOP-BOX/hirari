//! Broadcast Wave (EBU Tech 3285 / BWF) metadata serialization and WAV
//! chunk embedding, plus iXML sidecar serialization.

use super::{BroadcastWaveChunk, IxmlChannelRole, IxmlChunk};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const BEXT_FIXED_BYTES: usize = 602;
const MAX_WAV_METADATA_CHUNK_BYTES: u64 = 4 * 1024 * 1024;

fn ascii_field(text: &str, max: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(max);
    for character in text.chars() {
        if out.len() >= max {
            break;
        }
        out.push(if character.is_ascii() && !character.is_ascii_control() {
            character as u8
        } else {
            b'?'
        });
    }
    out.resize(max, 0);
    out
}

fn ascii_history(text: &str, max: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for character in text.chars() {
        if out.len() >= max {
            break;
        }
        out.push(if character.is_ascii() && !character.is_ascii_control() {
            character as u8
        } else {
            b'?'
        });
    }
    out
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn role_label(role: IxmlChannelRole) -> &'static str {
    match role {
        IxmlChannelRole::Left => "L",
        IxmlChannelRole::Right => "R",
        IxmlChannelRole::LeftMix => "M1",
        IxmlChannelRole::RightMix => "M2",
        IxmlChannelRole::Center => "C",
        IxmlChannelRole::Lfe => "LFE",
        IxmlChannelRole::SurroundLeft => "Ls",
        IxmlChannelRole::SurroundRight => "Rs",
        IxmlChannelRole::Unspecified => "",
    }
}

fn format_rate(rate: f64) -> String {
    let text = format!("{rate:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

impl BroadcastWaveChunk {
    /// Serializes the bext payload: the fixed 602-byte EBU Tech 3285 body
    /// (version 2, unknown loudness fields zeroed) followed by the ASCII
    /// coding history. Returns `None` when validation fails.
    pub fn to_bext_bytes(&self) -> Option<Vec<u8>> {
        if !self.validate() {
            return None;
        }
        let history = ascii_history(&self.coding_history, 4096);
        let mut out = vec![0u8; BEXT_FIXED_BYTES + history.len()];
        let mut write_slice = |offset: usize, bytes: &[u8]| {
            out[offset..offset + bytes.len()].copy_from_slice(bytes);
        };
        write_slice(0, &ascii_field(&self.description, 256));
        write_slice(256, &ascii_field(&self.originator, 32));
        write_slice(288, &ascii_field(&self.originator_reference, 32));
        write_slice(320, &ascii_field(&self.origination_date, 10));
        write_slice(330, &ascii_field(&self.origination_time, 8));
        write_slice(338, &(self.time_reference_samples as u32).to_le_bytes());
        write_slice(342, &((self.time_reference_samples >> 32) as u32).to_le_bytes());
        write_slice(346, &2u16.to_le_bytes());
        // UMID (64 bytes) and the five loudness fields stay zero.
        write_slice(602, &history);
        Some(out)
    }
}

impl IxmlChunk {
    /// Serializes the chunk as an iXML 1.5 BWFXML document. Channel roles map
    /// to conventional BWF track FUNCTION labels; `tempo_bpm`, when present,
    /// is carried in the Tempo extension used by this writer.
    pub fn to_xml(&self) -> Option<String> {
        if !self.validate() {
            return None;
        }
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<BWFXML>\n<IXML_VERSION>1.5</IXML_VERSION>\n",
        );
        xml.push_str(&format!(
            "<PROJECT>{}</PROJECT>\n",
            xml_escape(self.project.trim())
        ));
        xml.push_str(&format!("<NOTE>{}</NOTE>\n", xml_escape(self.author.trim())));
        xml.push_str("<SPEED>\n");
        xml.push_str(&format!(
            "<TIMECODE_RATE>{}</TIMECODE_RATE>\n",
            format_rate(self.frame_rate)
        ));
        xml.push_str("<TIMECODE_FLAG>NDF</TIMECODE_FLAG>\n</SPEED>\n");
        if let Some(tempo) = self.tempo_bpm {
            xml.push_str(&format!("<TEMPO>{tempo:.3}</TEMPO>\n"));
        }
        xml.push_str("<TRACK_LIST>\n");
        for (index, role) in self.channel_roles.iter().enumerate() {
            let index = index + 1;
            let label = role_label(*role);
            xml.push_str("<TRACK>\n");
            xml.push_str(&format!("<CHANNEL_INDEX>{index}</CHANNEL_INDEX>\n"));
            xml.push_str(&format!("<INTERLEAVE_INDEX>{index}</INTERLEAVE_INDEX>\n"));
            xml.push_str(&format!("<NAME>{label}</NAME>\n"));
            xml.push_str(&format!("<FUNCTION>{label}</FUNCTION>\n</TRACK>\n"));
        }
        xml.push_str("</TRACK_LIST>\n</BWFXML>\n");
        (xml.len() <= MAX_WAV_METADATA_CHUNK_BYTES as usize).then_some(xml)
    }
}

fn wav_chunk(id: &[u8; 4], payload: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
}

fn temp_sibling(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("master.wav");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    path.with_file_name(format!(".{name}.bwf-{}-{stamp}.tmp", std::process::id()))
}

/// Inserts or replaces the `bext` and/or `iXML` chunks in a RIFF/WAVE file,
/// keeping existing chunks (including `data`) byte-for-byte intact. The new
/// chunks are written immediately after the WAVE header, as BWF recommends,
/// and publication is atomic through a sibling temporary file.
pub fn embed_broadcast_metadata(
    path: &Path,
    chunk: Option<&BroadcastWaveChunk>,
    ixml: Option<&IxmlChunk>,
) -> Result<u64, &'static str> {
    if chunk.is_none() && ixml.is_none() {
        return Err("invalid_broadcast_metadata");
    }
    let bext = match chunk {
        Some(chunk) => Some(chunk.to_bext_bytes().ok_or("invalid_broadcast_metadata")?),
        None => None,
    };
    let ixml_bytes = match ixml {
        Some(ixml) => Some(
            ixml.to_xml()
                .ok_or("invalid_broadcast_metadata")?
                .into_bytes(),
        ),
        None => None,
    };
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
    let mut removed_bytes = 0u64;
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
        if &chunk_header[0..4] == b"bext" || &chunk_header[0..4] == b"iXML" {
            removed_bytes += total;
        } else {
            kept.push((offset, total));
        }
        offset += total;
    }
    let mut inserted = Vec::new();
    if let Some(payload) = &bext {
        wav_chunk(b"bext", payload, &mut inserted);
    }
    if let Some(payload) = &ixml_bytes {
        wav_chunk(b"iXML", payload, &mut inserted);
    }
    let new_data_len = file_len
        .checked_sub(8 + removed_bytes)
        .and_then(|len| len.checked_add(inserted.len() as u64))
        .and_then(|len| u32::try_from(len).ok())
        .ok_or("wav_too_large")?;
    let temp = temp_sibling(path);
    let write_result = (|| -> io::Result<()> {
        let mut out = OpenOptions::new().write(true).create_new(true).open(&temp)?;
        out.write_all(b"RIFF")?;
        out.write_all(&new_data_len.to_le_bytes())?;
        out.write_all(b"WAVE")?;
        out.write_all(&inserted)?;
        for (start, total) in &kept {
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
pub struct WavBroadcastMetadata {
    pub bext: Option<BroadcastWaveChunk>,
    pub ixml: Option<String>,
}

fn read_fixed_ascii(bytes: &[u8], offset: usize, len: usize) -> String {
    let field = &bytes[offset..offset + len];
    let end = field.iter().position(|byte| *byte == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).trim_end().to_owned()
}

fn find_wav_chunk(path: &Path, id: &[u8; 4]) -> Result<Option<Vec<u8>>, &'static str> {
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
        let size =
            u32::from_le_bytes(chunk_header[4..8].try_into().unwrap_or([0; 4])) as u64;
        if size > file_len - offset - 8 {
            return Err("invalid_wav");
        }
        if &chunk_header[0..4] == id {
            if size > MAX_WAV_METADATA_CHUNK_BYTES {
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

fn parse_bext(bytes: &[u8]) -> Result<BroadcastWaveChunk, &'static str> {
    if bytes.len() < BEXT_FIXED_BYTES {
        return Err("invalid_bext");
    }
    let low = u32::from_le_bytes(bytes[338..342].try_into().map_err(|_| "invalid_bext")?);
    let high = u32::from_le_bytes(bytes[342..346].try_into().map_err(|_| "invalid_bext")?);
    let chunk = BroadcastWaveChunk {
        description: read_fixed_ascii(bytes, 0, 256),
        originator: read_fixed_ascii(bytes, 256, 32),
        originator_reference: read_fixed_ascii(bytes, 288, 32),
        origination_date: read_fixed_ascii(bytes, 320, 10),
        origination_time: read_fixed_ascii(bytes, 330, 8),
        time_reference_samples: u64::from(low) | (u64::from(high) << 32),
        coding_history: read_fixed_ascii(bytes, 602, bytes.len() - 602),
    };
    if !chunk.validate() {
        return Err("invalid_bext");
    }
    Ok(chunk)
}

/// Reads the bext and iXML chunks back from a RIFF/WAVE file. A file without
/// either chunk returns empty options; malformed chunks answer with stable
/// codes instead of guessing.
pub fn read_wav_broadcast_metadata(path: &Path) -> Result<WavBroadcastMetadata, &'static str> {
    let bext = match find_wav_chunk(path, b"bext")? {
        Some(bytes) => Some(parse_bext(&bytes)?),
        None => None,
    };
    let ixml = match find_wav_chunk(path, b"iXML")? {
        Some(bytes) => Some(String::from_utf8(bytes).map_err(|_| "invalid_ixml")?),
        None => None,
    };
    Ok(WavBroadcastMetadata { bext, ixml })
}
