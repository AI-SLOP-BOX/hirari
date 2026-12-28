//! OpenUtau bridge metadata.
//!
//! OpenUtau is a standalone vocal editor rather than AU/VST3/CLAP. Hirari
//! therefore embeds its source/render relationship in the project model and
//! treats the rendered WAV as the audio-region input. This keeps the DAW
//! project deterministic without pretending that OpenUtau is an audio plugin.

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
const HEADER_PROBE_BYTES: usize = 1024 * 1024;
const DEFAULT_APP_PATH: &str = "/Applications/OpenUtau.app";

/// Resolve the OpenUtau application without baking a user's installation
/// layout into the project.  Forks and CI can point at a portable/test build
/// with `HIRARI_OPENUTAU_APP`; the default preserves the normal macOS install.
pub fn application_path() -> std::path::PathBuf {
    application_path_from(std::env::var_os("HIRARI_OPENUTAU_APP"))
}

fn application_path_from(configured: Option<std::ffi::OsString>) -> std::path::PathBuf {
    configured
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(DEFAULT_APP_PATH))
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OpenUtauStatus {
    pub installed: bool,
    pub app_path: Option<String>,
    pub singer_root: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OpenUtauFileAudit {
    pub source_path: String,
    pub rendered_audio_path: String,
    pub source_hash: String,
    pub rendered_audio_hash: String,
    pub rendered_audio_bytes: u64,
    pub rendered_sample_rate: Option<u32>,
    pub rendered_channels: Option<u16>,
    pub rendered_frames: Option<u64>,
    #[serde(default)]
    pub source_note_count: u64,
    #[serde(default)]
    pub source_singers: Vec<String>,
}

/// A bounded, format-neutral note representation for the in-DAW vocal editor.
/// UST uses tick positions while USTX uses the same project tick domain; the
/// caller converts ticks to beats using the project resolution.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OpenUtauNotePreview {
    pub position: u64,
    pub duration: u64,
    pub pitch: Option<u16>,
    pub lyric: String,
}

/// Parse vocal notes without launching OpenUtau. This is intentionally a
/// bounded control-plane parser: malformed notes are skipped and the result
/// is capped so a hostile source file cannot exhaust the UI model.
pub fn parse_notes(path: &str) -> Vec<OpenUtauNotePreview> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    if bytes.len() > MAX_SOURCE_BYTES as usize {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let extension = Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if extension == "ust" {
        parse_ust_notes(&text)
    } else {
        parse_ustx_notes(&text)
    }
}

/// Convert OpenUtau ticks into Hirari's canonical sample-based MIDI contract.
/// This keeps the source editor's timing resolution explicit and rejects any
/// conversion that would overflow the project timeline.
pub fn notes_as_midi(
    path: &str,
    track_id: u32,
    sample_rate: u32,
    ticks_per_beat: u32,
) -> Result<Vec<crate::project_contracts::MidiNoteContract>, String> {
    validate_source_file(path)?;
    if !crate::dsp_limits::is_supported_sample_rate(f64::from(sample_rate))
        || ticks_per_beat == 0
    {
        return Err("OpenUtau MIDI conversion requires a supported sample rate and PPQ".into());
    }
    let notes = parse_notes(path);
    let mut result = Vec::with_capacity(notes.len());
    for note in notes {
        let Some(pitch) = note.pitch else { continue };
        if pitch > 127 || note.duration == 0 {
            continue;
        }
        let start = (u128::from(note.position) * u128::from(sample_rate))
            .checked_div(u128::from(ticks_per_beat))
            .ok_or_else(|| "OpenUtau note start conversion failed".to_owned())?;
        let length = (u128::from(note.duration) * u128::from(sample_rate))
            .checked_div(u128::from(ticks_per_beat))
            .ok_or_else(|| "OpenUtau note length conversion failed".to_owned())?;
        let start_sample =
            u64::try_from(start).map_err(|_| "OpenUtau note start overflows sample timeline")?;
        let length_samples = u64::try_from(length.max(1))
            .map_err(|_| "OpenUtau note length overflows sample timeline")?;
        let contract = crate::project_contracts::MidiNoteContract {
            region_id: 0,
            midi_channel: 0,
            track_id,
            pitch: pitch as u8,
            articulation: 0,
            velocity: 100,
            start_sample,
            length_samples,
            lyric: note.lyric,
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 5_000,
            portamento_samples: 0,
            probability: 100,
            repeat_count: 1,
            take_id: 0,
            voice: 0,
            grace: false,
            stem_up: None,
            fermata: false,
            volta: 0,
            slur_start: false,
            slur_end: false,
            hairpin: 0,
            breath: false,
            ottava: 0,
            ornament: 0,
            arpeggio: false,
            tremolo: 0,
            gliss_start: false,
            gliss_end: false,
            cue: false,
            harmonic: false,
            fingering: 0,
            let_ring: false,
            slash_head: false,
            string_number: 0,
            parenthesized: false,
            note_expression: Vec::new(),
        
            muted: false,};
        contract.validate().map_err(|error| error.to_string())?;
        result.push(contract);
    }
    Ok(result)
}

fn parse_ust_notes(text: &str) -> Vec<OpenUtauNotePreview> {
    let mut notes = Vec::new();
    let mut position = 0u64;
    let mut duration = None;
    let mut pitch = None;
    let mut lyric = String::new();
    let flush = |notes: &mut Vec<OpenUtauNotePreview>,
                 position: &mut u64,
                 duration: &mut Option<u64>,
                 pitch: &mut Option<u16>,
                 lyric: &mut String| {
        if let (Some(length), Some(note_pitch)) = (*duration, *pitch) {
            if length > 0 && notes.len() < 4096 {
                notes.push(OpenUtauNotePreview {
                    position: *position,
                    duration: length,
                    pitch: Some(note_pitch),
                    lyric: lyric.clone(),
                });
            }
            *position = position.saturating_add(length);
        }
        *duration = None;
        *pitch = None;
        lyric.clear();
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("[#") {
            flush(
                &mut notes,
                &mut position,
                &mut duration,
                &mut pitch,
                &mut lyric,
            );
        } else if let Some(value) = trimmed.strip_prefix("Length=") {
            duration = value.trim().parse::<u64>().ok();
        } else if let Some(value) = trimmed.strip_prefix("NoteNum=") {
            pitch = value
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|value| *value <= 127);
        } else if let Some(value) = trimmed.strip_prefix("Lyric=") {
            lyric = value.trim().trim_matches('"').to_owned();
        }
    }
    flush(
        &mut notes,
        &mut position,
        &mut duration,
        &mut pitch,
        &mut lyric,
    );
    notes
}

fn parse_ustx_notes(text: &str) -> Vec<OpenUtauNotePreview> {
    let mut notes = Vec::new();
    let mut position = None;
    let mut duration = None;
    let mut pitch = None;
    let mut lyric = String::new();
    let flush = |notes: &mut Vec<OpenUtauNotePreview>,
                 position: &mut Option<u64>,
                 duration: &mut Option<u64>,
                 pitch: &mut Option<u16>,
                 lyric: &mut String| {
        if let (Some(start), Some(length)) = (*position, *duration) {
            if length > 0 && notes.len() < 4096 {
                notes.push(OpenUtauNotePreview {
                    position: start,
                    duration: length,
                    pitch: *pitch,
                    lyric: lyric.clone(),
                });
            }
        }
        *position = None;
        *duration = None;
        *pitch = None;
        lyric.clear();
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("- position:") {
            flush(
                &mut notes,
                &mut position,
                &mut duration,
                &mut pitch,
                &mut lyric,
            );
            position = trimmed
                .strip_prefix("- position:")
                .and_then(|value| value.trim().parse().ok());
        } else if let Some(value) = trimmed.strip_prefix("position:") {
            position = value.trim().parse().ok();
        } else if let Some(value) = trimmed.strip_prefix("- duration:") {
            duration = value.trim().parse().ok();
        } else if let Some(value) = trimmed.strip_prefix("duration:") {
            duration = value.trim().parse().ok();
        } else if let Some(value) = trimmed.strip_prefix("tone:") {
            pitch = value
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|value| *value <= 127);
        } else if let Some(value) = trimmed.strip_prefix("- tone:") {
            pitch = value
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|value| *value <= 127);
        } else if let Some(value) = trimmed.strip_prefix("lyric:") {
            lyric = value.trim().trim_matches('"').to_owned();
        } else if let Some(value) = trimmed.strip_prefix("- lyric:") {
            lyric = value.trim().trim_matches('"').to_owned();
        }
    }
    flush(
        &mut notes,
        &mut position,
        &mut duration,
        &mut pitch,
        &mut lyric,
    );
    notes
}

pub fn status() -> OpenUtauStatus {
    let app = application_path();
    let singer = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .map(|home| home.join("Library/OpenUtau/Singers"))
        .filter(|path| path.is_dir());
    OpenUtauStatus {
        installed: app.is_dir(),
        app_path: app.is_dir().then(|| app.display().to_string()),
        singer_root: singer.map(|path| path.display().to_string()),
    }
}

pub fn validate_source(path: &str) -> Result<(), String> {
    let path = Path::new(path);
    if path
        .extension()
        .and_then(|v| v.to_str())
        .map(|v| v.eq_ignore_ascii_case("ustx") || v.eq_ignore_ascii_case("ust"))
        .unwrap_or(false)
    {
        return Ok(());
    }
    Err("OpenUtau source must use the .ustx or .ust extension".into())
}

/// Validate a source at an external-process boundary.  `validate_source` is
/// intentionally structural so project loading can report missing assets;
/// import/parse operations must additionally reject missing, non-regular, or
/// oversized files before they enter the editor.
pub fn validate_source_file(path: &str) -> Result<(), String> {
    validate_source(path)?;
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("OpenUtau source cannot be read: {error}"))?;
    if !metadata.is_file() {
        return Err("OpenUtau source is not a regular file".into());
    }
    if metadata.len() > MAX_SOURCE_BYTES {
        return Err("OpenUtau source exceeds the 64 MiB limit".into());
    }
    Ok(())
}

/// Return a bounded note summary for the embedded vocal editor.  Include the
/// actual tick span and MIDI pitch, not only a lyric label: this makes timing,
/// length, and pitch mistakes visible before launching the external editor.
/// The summary is parsed on the control thread and is never used by audio.
pub fn note_preview(path: &str) -> Vec<String> {
    parse_notes(path)
        .into_iter()
        .take(256)
        .enumerate()
        .map(|(index, note)| {
            let label = note
                .pitch
                .map(|pitch| format!("{} / {}", pitch, pitch_name(pitch)))
                .unwrap_or_else(|| "-- / unknown".to_owned());
            let end = note.position.saturating_add(note.duration);
            let lyric = if note.lyric.is_empty() {
                "…"
            } else {
                note.lyric.as_str()
            };
            format!(
                "#{:03}  tick {:>6}–{:>6}  len {:>5}  {}  ·  {}",
                index + 1,
                note.position,
                end,
                note.duration,
                label,
                lyric.replace(['\n', '\r'], " ")
            )
        })
        .collect()
}

fn pitch_name(note: u16) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let octave = (note / 12) as i32 - 1;
    format!("{}{}", NAMES[(note % 12) as usize], octave)
}

pub fn validate_render(path: &str) -> Result<(), String> {
    let path = Path::new(path);
    if matches!(
        path.extension()
            .and_then(|v| v.to_str())
            .map(|v| v.to_ascii_lowercase())
            .as_deref(),
        Some("wav" | "aif" | "aiff")
    ) {
        return Ok(());
    }
    Err("OpenUtau render must use WAV/AIFF extension".into())
}

pub fn validate_import_files(source: &str, render: &str) -> Result<(), String> {
    validate_source(source)?;
    validate_render(render)?;
    for (label, path) in [("source", source), ("rendered audio", render)] {
        let metadata = std::fs::symlink_metadata(path)
            .map_err(|_| format!("OpenUtau {label} file is missing"))?;
        if metadata.file_type().is_symlink() {
            return Err(format!("OpenUtau {label} must not be a symbolic link"));
        }
        if !metadata.is_file() {
            return Err(format!("OpenUtau {label} is not a regular file"));
        }
    }
    Ok(())
}

/// Build the persisted identity for an OpenUtau source/render pair.  This is
/// deliberately performed on the control thread; the audio callback never
/// reads or hashes external files.
pub fn audit_import_files(source: &str, render: &str) -> Result<OpenUtauFileAudit, String> {
    validate_import_files(source, render)?;
    let source_size = std::fs::metadata(source)
        .map_err(|error| format!("stat OpenUtau source: {error}"))?
        .len();
    if source_size > MAX_SOURCE_BYTES {
        return Err(format!(
            "OpenUtau source exceeds {} MiB limit",
            MAX_SOURCE_BYTES / (1024 * 1024)
        ));
    }
    let source_bytes =
        std::fs::read(source).map_err(|error| format!("read OpenUtau source: {error}"))?;
    let render_size = std::fs::metadata(render)
        .map_err(|error| format!("stat OpenUtau render: {error}"))?
        .len();
    let render_prefix = read_prefix(render, HEADER_PROBE_BYTES)?;
    let (sample_rate, channels, frames, data_end) = wav_metadata_prefix(&render_prefix);
    validate_render_payload(
        render,
        &render_prefix,
        render_size,
        sample_rate,
        channels,
        frames,
        data_end,
    )?;
    let (rendered_audio_hash, rendered_audio_bytes) = sha256_file(render)?;
    let (source_note_count, source_singers) = source_metadata(source, &source_bytes);
    Ok(OpenUtauFileAudit {
        source_path: source.to_owned(),
        rendered_audio_path: render.to_owned(),
        source_hash: sha256(&source_bytes),
        rendered_audio_hash,
        rendered_audio_bytes,
        rendered_sample_rate: sample_rate,
        rendered_channels: channels,
        rendered_frames: frames,
        source_note_count,
        source_singers,
    })
}

fn validate_render_payload(
    path: &str,
    bytes: &[u8],
    file_size: u64,
    sample_rate: Option<u32>,
    channels: Option<u16>,
    frames: Option<u64>,
    data_end: Option<u64>,
) -> Result<(), String> {
    let extension = Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "wav" => {
            if sample_rate.is_none()
                || channels.is_none()
                || frames.unwrap_or(0) == 0
                || file_size < 12
                || data_end.is_none_or(|end| end > file_size)
            {
                return Err(
                    "OpenUtau WAV render has no valid non-empty RIFF/WAVE audio payload".into(),
                );
            }
        }
        "aif" | "aiff" => {
            if bytes.len() < 12
                || &bytes[0..4] != b"FORM"
                || !matches!(&bytes[8..12], b"AIFF" | b"AIFC")
            {
                return Err("OpenUtau AIFF render has no valid FORM/AIFF payload".into());
            }
        }
        _ => return Err("OpenUtau render extension is unsupported".into()),
    }
    Ok(())
}

fn source_metadata(path: &str, bytes: &[u8]) -> (u64, Vec<String>) {
    let text = String::from_utf8_lossy(bytes);
    let extension = Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if extension == "ustx" {
        let note_count = text
            .lines()
            .filter(|line| line.trim_start().starts_with("- position:"))
            .count() as u64;
        let mut singers = Vec::new();
        for line in text.lines() {
            if let Some(value) = line.trim().strip_prefix("- singer:") {
                let singer = value.trim().trim_matches('"').to_owned();
                if !singer.is_empty() && !singers.contains(&singer) {
                    singers.push(singer);
                }
            }
        }
        return (note_count, singers);
    }

    let mut note_count = 0u64;
    let mut has_note_num = false;
    for line in text.lines() {
        if line.starts_with("#[") {
            if has_note_num {
                note_count += 1;
            }
            has_note_num = false;
        } else if let Some(value) = line.strip_prefix("NoteNum=") {
            has_note_num = value.trim().parse::<u16>().is_ok();
        }
    }
    if has_note_num {
        note_count += 1;
    }
    (note_count, Vec::new())
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn read_prefix(path: &str, limit: usize) -> Result<Vec<u8>, String> {
    let mut file = File::open(path).map_err(|error| format!("open OpenUtau render: {error}"))?;
    let mut prefix = vec![0u8; limit];
    let read = file
        .read(&mut prefix)
        .map_err(|error| format!("read OpenUtau render header: {error}"))?;
    prefix.truncate(read);
    Ok(prefix)
}

fn sha256_file(path: &str) -> Result<(String, u64), String> {
    let mut file = File::open(path).map_err(|error| format!("open OpenUtau render: {error}"))?;
    // Keep the explicit seek so a future caller can reuse this helper after a
    // header probe without accidentally hashing from the current offset.
    file.seek(SeekFrom::Start(0))
        .map_err(|error| format!("seek OpenUtau render: {error}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 1024 * 1024];
    let mut total = 0u64;
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| format!("hash OpenUtau render: {error}"))?;
        if count == 0 {
            break;
        }
        total = total
            .checked_add(count as u64)
            .ok_or_else(|| "OpenUtau render size overflow".to_owned())?;
        hasher.update(&buffer[..count]);
    }
    let hash = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((hash, total))
}

/// Parse the RIFF/RF64 header without requiring the complete data payload to
/// be resident in memory. The full-file size is checked by the caller; this
/// helper only needs enough bytes to reach fmt/data metadata.
fn wav_metadata_prefix(bytes: &[u8]) -> (Option<u32>, Option<u16>, Option<u64>, Option<u64>) {
    if bytes.len() < 12
        || (&bytes[0..4] != b"RIFF" && &bytes[0..4] != b"RF64")
        || &bytes[8..12] != b"WAVE"
    {
        return (None, None, None, None);
    }
    let mut offset = 12usize;
    let mut sample_rate = None;
    let mut channels = None;
    let mut block_align = None;
    let mut rf64_data_bytes = None;
    while offset.checked_add(8).is_some_and(|end| end <= bytes.len()) {
        let id = &bytes[offset..offset + 4];
        let size32 = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap());
        let start = offset + 8;
        if id == b"ds64" && size32 >= 16 {
            if start.checked_add(16).is_none_or(|end| end > bytes.len()) {
                return (None, None, None, None);
            }
            rf64_data_bytes = Some(u64::from_le_bytes(
                bytes[start + 8..start + 16].try_into().unwrap(),
            ));
        }
        if id == b"fmt " {
            if size32 < 16 || start.checked_add(16).is_none_or(|end| end > bytes.len()) {
                return (None, None, None, None);
            }
            channels = Some(u16::from_le_bytes(
                bytes[start + 2..start + 4].try_into().unwrap(),
            ));
            sample_rate = Some(u32::from_le_bytes(
                bytes[start + 4..start + 8].try_into().unwrap(),
            ));
            block_align = Some(u16::from_le_bytes(
                bytes[start + 12..start + 14].try_into().unwrap(),
            ));
        } else if id == b"data" {
            let data_size = if size32 == u32::MAX {
                match rf64_data_bytes {
                    Some(size) => size,
                    None => return (None, None, None, None),
                }
            } else {
                u64::from(size32)
            };
            let Some(data_end) = (start as u64).checked_add(data_size) else {
                return (None, None, None, None);
            };
            return (
                sample_rate,
                channels,
                block_align
                    .filter(|align| *align > 0)
                    .map(|align| data_size / u64::from(align)),
                Some(data_end),
            );
        }
        let Some(padded) = u64::from(size32).checked_add(u64::from(size32 & 1)) else {
            return (None, None, None, None);
        };
        let Ok(padded) = usize::try_from(padded) else {
            return (None, None, None, None);
        };
        let Some(next) = start.checked_add(padded) else {
            return (None, None, None, None);
        };
        offset = next;
        if offset > bytes.len() {
            break;
        }
    }
    (sample_rate, channels, None, None)
}

#[cfg(test)]
#[path = "openutau_tests.rs"]
mod openutau_tests;

#[cfg(test)]
mod notes_as_midi_rate_tests {
    use super::*;

    #[test]
    fn midi_conversion_uses_the_shared_sample_rate_range() {
        // Converted note positions land on the project timeline at this
        // rate, so the conversion entrance admits only the shared
        // 8_000..=384_000 Hz range like the command validation in front
        // of it, instead of every positive rate.
        let path = std::env::temp_dir().join(format!(
            "hirari-openutau-rate-gate-{}.ustx",
            std::process::id()
        ));
        std::fs::write(
            &path,
            "- position: 0\n  duration: 480\n  tone: 60\n  lyric: a\n",
        )
        .unwrap();
        let source = path.to_str().unwrap();

        for rejected in [0, 1, 100, 7_999, 384_001, u32::MAX] {
            let error = notes_as_midi(source, 1, rejected, 480).unwrap_err();
            assert!(
                error.contains("supported sample rate"),
                "rate {rejected} must be refused as unsupported: {error}"
            );
        }
        for accepted in [8_000, 44_100, 384_000] {
            let notes = notes_as_midi(source, 1, accepted, 480).unwrap();
            assert_eq!(notes.len(), 1, "rate {accepted}");
            assert_eq!(notes[0].start_sample, 0);
            assert_eq!(notes[0].length_samples, u64::from(accepted));
            assert_eq!(notes[0].pitch, 60);
        }

        let _ = std::fs::remove_file(&path);
    }
}
