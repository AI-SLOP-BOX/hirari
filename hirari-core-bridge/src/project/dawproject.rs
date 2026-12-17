//! DAWproject 1.0 import/export for exchanging a Hirari arrangement with other DAWs.
//! Audio is embedded; tracks, audio clips, MIDI notes, tempo, meter, and
//! arrangement markers are represented in the portable project XML. The
//! import/export families and the XML/JSON primitives were split into
//! sibling modules; see dawproject_import.rs, dawproject_export.rs and
//! dawproject_parse.rs.

use crate::persistence::ProjectMetadata;
use crate::project::{ProjectDocument, ProjectRegion, ProjectTrack};
use crate::project_contracts::{
    AutomationPointContract, MarkerContract, MidiNoteContract, TempoEventContract,
    TimeSignatureEventContract, WarpMarkerContract,
};
use crate::xml_attribute::escape_xml;
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::{Component, Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const MAX_MEDIA_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_TOTAL_MEDIA_BYTES: u64 = 8 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DawProjectExportReport {
    pub track_count: usize,
    pub audio_clip_count: usize,
    pub midi_note_count: usize,
    pub embedded_media_count: usize,
    pub unsupported_plugin_count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DawProjectImportReport {
    pub track_count: usize,
    pub audio_clip_count: usize,
    pub midi_note_count: usize,
    pub embedded_media_count: usize,
    pub unsupported_plugin_count: usize,
}

/// Canonical-equivalent spelling of `path`, mirroring the vendkey
/// canonical-key logic in
/// `project_contracts::normalized_plugin_probe_registry_key`: a path
/// that canonicalizes yields its canonical form; otherwise the
/// nearest existing ancestor is canonicalized and the remainder is
/// appended with lexical `.`/`..` resolution (no filesystem access
/// for the remainder, so a missing intermediate cancelled by a later
/// `..` still resolves); only when no ancestor canonicalizes does
/// the result fall back to a purely lexical absolute form. The
/// archive seam (`project_archive_io::resolve_path_checked`) carries
/// a local copy of this helper; keep the two in step.
fn canonical_equivalent_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical;
    }
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        let Ok(canonical) = fs::canonicalize(ancestor) else {
            continue;
        };
        let Ok(remainder) = path.strip_prefix(ancestor) else {
            continue;
        };
        let mut resolved = canonical;
        for component in remainder.components() {
            match component {
                Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
                Component::ParentDir => {
                    resolved.pop();
                }
                Component::Normal(part) => resolved.push(part),
            }
        }
        return resolved;
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            Component::RootDir => resolved.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(part) => resolved.push(part),
        }
    }
    if resolved.as_os_str().is_empty() {
        path.to_path_buf()
    } else {
        resolved
    }
}

/// Resolves a region's stored media path the way native load/save does
/// (`validate_region_asset_files` in `project_validation.rs`):
/// followed metadata is accepted (a final-component symlink to a regular
/// file is legitimate media), but a *relative* stored path must still
/// resolve — after following every symlink — inside the project
/// directory. A relative in-project symlink to an external file is
/// refused by name instead of being embedded byte-for-byte, while an
/// *absolute* stored path is allowed by design wherever it points.
///
/// The returned path is the canonical resolved target, so the format
/// check, the Symphonia hint in [`read_audio_info`], and the extension
/// of the embedded archive filename in `dawproject_export.rs` all
/// describe the target's bytes rather than a link name that may lie
/// (`link.wav` -> `real.flac` embeds as `.flac`, never as `.wav`).
///
/// Root-spelling fallback, aligned with the archive seam
/// (`resolve_path_checked` in `project_archive_io.rs`): when the
/// source-root spelling contains a missing intermediate that a later
/// `..` cancels lexically (e.g. root `ghost/../proj` with no
/// `ghost`), kernel `stat`/`realpath` fail on both the root and the
/// resolved spelling even though the lexical target exists. That
/// alone must not refuse: containment is then decided between
/// canonical-equivalent spellings (see [`canonical_equivalent_path`],
/// mirroring the vendkey logic in
/// `project_contracts::normalized_plugin_probe_registry_key`), and
/// the equivalent target's own canonical form is returned. A
/// genuinely missing target is still refused by name as missing
/// media, and an absolute stored path keeps its existing behavior.
fn resolve_region_path(source_root: &Path, region: &ProjectRegion) -> Result<PathBuf> {
    let path = Path::new(&region.path);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        source_root.join(path)
    };
    if path.is_absolute() {
        if !resolved.is_file() {
            bail!(
                "audio media is missing for region {}: {}",
                region.id,
                resolved.display()
            );
        }
        let canonical = fs::canonicalize(&resolved).with_context(|| {
            format!(
                "could not resolve region {} asset {}",
                region.id,
                resolved.display()
            )
        })?;
        supported_audio_extension(canonical.to_string_lossy().as_ref())
            .context("DAWproject audio format is unsupported")?;
        return Ok(canonical);
    }
    let canonical = if resolved.is_file() {
        fs::canonicalize(&resolved).with_context(|| {
            format!(
                "could not resolve region {} asset {}",
                region.id,
                resolved.display()
            )
        })?
    } else {
        let equivalent = canonical_equivalent_path(&resolved);
        if !equivalent.is_file() {
            bail!(
                "audio media is missing for region {}: {}",
                region.id,
                resolved.display()
            );
        }
        fs::canonicalize(&equivalent).unwrap_or(equivalent)
    };
    let canonical_root = canonical_equivalent_path(source_root);
    if !canonical.starts_with(&canonical_root) {
        bail!(
            "region {} asset escapes the project directory: {} (resolved to {})",
            region.id,
            region.path,
            canonical.display()
        );
    }
    supported_audio_extension(canonical.to_string_lossy().as_ref())
        .context("DAWproject audio format is unsupported")?;
    Ok(canonical)
}

fn supported_audio_extension(path: &str) -> Option<&'static str> {
    let extension = Path::new(path).extension()?.to_str()?;
    match extension.to_ascii_lowercase().as_str() {
        "wav" | "rf64" | "aif" | "aiff" | "flac" | "mp3" | "ogg" | "aac" | "m4a" => {
            // Return a stable lowercase extension so extracted assets keep a
            // decoder-recognized suffix on every platform.
            Some(match extension.to_ascii_lowercase().as_str() {
                "aif" => "aif",
                "aiff" => "aiff",
                "rf64" => "rf64",
                "flac" => "flac",
                "mp3" => "mp3",
                "ogg" => "ogg",
                "aac" => "aac",
                "m4a" => "m4a",
                _ => "wav",
            })
        }
        _ => None,
    }
}

/// Read the authoritative media properties through Symphonia so DAWproject
/// interchange can preserve common compressed and lossless source formats.
/// WAV falls back to Hirari's bounded parser for variants Symphonia rejects.
fn read_audio_info(path: &Path) -> Result<(u16, u32, u64)> {
    let decoded = (|| -> Result<(u16, u32, u64)> {
        use symphonia::core::codecs::DecoderOptions;
        use symphonia::core::errors::Error as SymphoniaError;
        use symphonia::core::formats::FormatOptions;
        use symphonia::core::io::MediaSourceStream;
        use symphonia::core::meta::MetadataOptions;
        use symphonia::core::probe::Hint;

        let file =
            File::open(path).with_context(|| format!("could not read {}", path.display()))?;
        let source = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
            hint.with_extension(extension);
        }
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                source,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .context("unsupported or invalid audio file")?;
        let mut format = probed.format;
        let track = format
            .default_track()
            .context("audio file has no default track")?;
        let track_id = track.id;
        let params = track.codec_params.clone();
        let sample_rate = params
            .sample_rate
            .context("audio file has no sample rate")?;
        let channels = params
            .channels
            .context("audio file has no channel layout")?
            .count();
        if !(1..=384_000).contains(&sample_rate) || !(1..=32).contains(&channels) {
            bail!("audio sample rate or channel count is unsupported");
        }
        let mut decoder = symphonia::default::get_codecs()
            .make(&params, &DecoderOptions::default())
            .context("audio codec is unsupported")?;
        let mut frames = 0u64;
        loop {
            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(SymphoniaError::IoError(error))
                    if error.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    break
                }
                Err(SymphoniaError::ResetRequired) => {
                    bail!("chained audio streams are unsupported in DAWproject media")
                }
                Err(error) => return Err(error).context("audio packet read failed"),
            };
            if packet.track_id() != track_id {
                continue;
            }
            let decoded = decoder
                .decode(&packet)
                .context("audio packet decode failed")?;
            frames = frames
                .checked_add(decoded.frames() as u64)
                .context("audio frame count overflow")?;
        }
        Ok((channels as u16, sample_rate, frames))
    })();
    match decoded {
        Ok(info) => Ok(info),
        Err(error) if supported_audio_extension(path.to_string_lossy().as_ref()) == Some("wav") => {
            read_wav_info(path).map_err(|fallback| {
                anyhow::anyhow!("{error}; WAV metadata fallback failed: {fallback}")
            })
        }
        Err(error) => Err(error),
    }
}

fn samples_to_beats(
    samples: u64,
    sample_rate: f64,
    events: &[crate::project_contracts::TempoEventContract],
    base_bpm: f64,
) -> Result<f64> {
    if !sample_rate.is_finite() || sample_rate <= 0.0 || !base_bpm.is_finite() || base_bpm <= 0.0 {
        bail!("project sample rate or base tempo is invalid");
    }
    let mut ordered = events.to_vec();
    ordered.sort_by(|left, right| left.beat.total_cmp(&right.beat));
    if ordered.is_empty() || ordered.first().is_some_and(|event| event.beat > 0.0) {
        ordered.insert(
            0,
            crate::project_contracts::TempoEventContract {
                beat: 0.0,
                bpm: base_bpm,
                ramp: false,
            },
        );
    }
    let mut elapsed_samples = 0.0f64;
    for index in 0..ordered.len() {
        let current = &ordered[index];
        let Some(next) = ordered.get(index + 1) else {
            let seconds = (samples as f64 - elapsed_samples).max(0.0) / sample_rate;
            return Ok(current.beat + seconds * current.bpm / 60.0);
        };
        let beat_span = next.beat - current.beat;
        if beat_span < 0.0 || !current.bpm.is_finite() || current.bpm <= 0.0 {
            bail!("project tempo map is invalid");
        }
        let duration_seconds = if current.ramp {
            120.0 * beat_span / (current.bpm + next.bpm)
        } else {
            60.0 * beat_span / current.bpm
        };
        let segment_samples = duration_seconds * sample_rate;
        if samples as f64 <= elapsed_samples + segment_samples {
            let offset_seconds = (samples as f64 - elapsed_samples).max(0.0) / sample_rate;
            let beat_offset = if current.ramp && duration_seconds > 0.0 {
                let alpha = (next.bpm - current.bpm) / duration_seconds;
                if alpha.abs() < 1e-12 {
                    offset_seconds * current.bpm / 60.0
                } else {
                    (current.bpm * offset_seconds + 0.5 * alpha * offset_seconds.powi(2)) / 60.0
                }
            } else {
                offset_seconds * current.bpm / 60.0
            };
            return Ok(current.beat + beat_offset.clamp(0.0, beat_span));
        }
        elapsed_samples += segment_samples;
    }
    bail!("could not convert sample position to beats")
}

fn normalized_pan(pan: f32) -> f32 {
    ((pan.clamp(-1.0, 1.0) + 1.0) * 0.5).clamp(0.0, 1.0)
}

fn read_wav_info(path: &Path) -> Result<(u16, u32, u64)> {
    let mut file =
        File::open(path).with_context(|| format!("could not read {}", path.display()))?;
    let mut header = [0u8; 12];
    file.read_exact(&mut header)
        .context("WAV header is truncated")?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        bail!("DAWproject export currently requires RIFF WAV audio");
    }
    let (mut channels, mut sample_rate, mut block_align, mut data_bytes) = (None, None, None, None);
    loop {
        let mut chunk = [0u8; 8];
        match file.read_exact(&mut chunk) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(error) => return Err(error).context("could not inspect WAV chunks"),
        }
        let size = u32::from_le_bytes(chunk[4..8].try_into().unwrap()) as u64;
        match &chunk[0..4] {
            b"fmt " if size >= 16 && size <= 4096 => {
                let mut fmt = vec![0; size as usize];
                file.read_exact(&mut fmt)
                    .context("WAV format chunk is truncated")?;
                let format = u16::from_le_bytes(fmt[0..2].try_into().unwrap());
                if !matches!(format, 1 | 3 | 0xfffe) {
                    bail!("WAV encoding is unsupported for DAWproject export");
                }
                channels = Some(u16::from_le_bytes(fmt[2..4].try_into().unwrap()));
                sample_rate = Some(u32::from_le_bytes(fmt[4..8].try_into().unwrap()));
                block_align = Some(u16::from_le_bytes(fmt[12..14].try_into().unwrap()));
                if size % 2 != 0 {
                    file.seek(std::io::SeekFrom::Current(1))?;
                }
            }
            b"data" => {
                data_bytes = Some(size);
                file.seek(std::io::SeekFrom::Current(
                    i64::try_from(size).unwrap_or(i64::MAX),
                ))?;
                if size % 2 != 0 {
                    file.seek(std::io::SeekFrom::Current(1))?;
                }
            }
            _ => {
                file.seek(std::io::SeekFrom::Current(
                    i64::try_from(size).unwrap_or(i64::MAX),
                ))?;
                if size % 2 != 0 {
                    file.seek(std::io::SeekFrom::Current(1))?;
                }
            }
        }
    }
    let channels = channels.context("WAV format chunk is missing")?;
    let sample_rate = sample_rate.context("WAV sample rate is missing")?;
    let block_align = block_align.context("WAV block alignment is missing")?;
    let data_bytes = data_bytes.context("WAV data chunk is missing")?;
    if channels == 0 || sample_rate == 0 || block_align == 0 {
        bail!("WAV format metadata is invalid");
    }
    Ok((channels, sample_rate, data_bytes / u64::from(block_align)))
}

fn temporary_path(destination: &Path) -> PathBuf {
    let mut name = destination.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    destination.with_file_name(name)
}

fn timeline_position_to_samples(
    value: f64,
    unit: &str,
    sample_rate: f64,
    tempo_events: &[TempoEventContract],
    base_bpm: f64,
) -> Result<u64> {
    if !value.is_finite() || value < 0.0 {
        bail!("DAWproject timeline position is invalid");
    }
    let samples = match unit {
        "beats" => beats_to_samples(value, sample_rate, tempo_events, base_bpm)?,
        "seconds" => value * sample_rate,
        other => bail!("unsupported DAWproject timeline unit: {other}"),
    };
    if !samples.is_finite() || samples < 0.0 || samples > u64::MAX as f64 {
        bail!("DAWproject timeline position exceeds Hirari's sample range");
    }
    Ok(samples.round() as u64)
}

fn beats_to_samples(
    beats: f64,
    sample_rate: f64,
    events: &[TempoEventContract],
    base_bpm: f64,
) -> Result<f64> {
    if !beats.is_finite() || beats < 0.0 || !sample_rate.is_finite() || sample_rate <= 0.0 {
        bail!("tempo conversion input is invalid");
    }
    let ordered = normalize_tempo_events(events.to_vec(), base_bpm)?;
    let mut elapsed_seconds = 0.0;
    for (index, current) in ordered.iter().enumerate() {
        let Some(next) = ordered.get(index + 1) else {
            if beats <= current.beat {
                return Ok(elapsed_seconds * sample_rate);
            }
            return Ok(
                (elapsed_seconds + (beats - current.beat) * 60.0 / current.bpm) * sample_rate,
            );
        };
        let beat_span = next.beat - current.beat;
        if beat_span < 0.0 || current.bpm <= 0.0 || next.bpm <= 0.0 {
            bail!("DAWproject tempo map is invalid");
        }
        let duration_seconds = if current.ramp {
            120.0 * beat_span / (current.bpm + next.bpm)
        } else {
            60.0 * beat_span / current.bpm
        };
        if beats <= next.beat {
            let beat_offset = (beats - current.beat).max(0.0).min(beat_span);
            let seconds_offset = if current.ramp && duration_seconds > 0.0 {
                let alpha = (next.bpm - current.bpm) / duration_seconds;
                if alpha.abs() < 1e-12 {
                    beat_offset * 60.0 / current.bpm
                } else {
                    let discriminant = current.bpm.powi(2) + 120.0 * alpha * beat_offset;
                    if discriminant < 0.0 {
                        bail!("tempo ramp cannot be integrated");
                    }
                    (-current.bpm + discriminant.sqrt()) / alpha
                }
            } else {
                beat_offset * 60.0 / current.bpm
            };
            return Ok(
                (elapsed_seconds + seconds_offset.clamp(0.0, duration_seconds)) * sample_rate,
            );
        }
        elapsed_seconds += duration_seconds;
    }
    bail!("could not convert beats to samples")
}

#[path = "dawproject_parse.rs"]
mod parse_;
pub(in crate::dawproject) use parse_::*;
#[path = "dawproject_export.rs"]
mod export_;
pub use export_::export_dawproject_file;
#[path = "dawproject_import.rs"]
mod import_;
pub use import_::import_dawproject_file;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_contracts::{MarkerContract, MidiNoteContract, WarpMarkerContract};

    fn wav_bytes(frames: u32) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(44 + frames as usize * 2);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&48_000u32.to_le_bytes());
        bytes.extend_from_slice(&96_000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(frames * 2).to_le_bytes());
        bytes.resize(44 + frames as usize * 2, 0);
        bytes
    }

    fn note(track_id: u32, pitch: u8, start_sample: u64) -> MidiNoteContract {
        MidiNoteContract {
            track_id,
            region_id: 0,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 100,
            start_sample,
            length_samples: 4_800,
            lyric: String::new(),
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
        }
    }

    // The interchange promise: what export writes, import must read back
    // with tracks, clips, warps, notes and markers intact. This is the
    // first end-to-end DAWproject round trip in the tree.
    #[test]
    fn export_import_round_trip_preserves_arrangement() {
        let root = std::env::temp_dir().join(format!(
            "hirari-dawproject-roundtrip-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("tone.wav"), wav_bytes(4_800)).unwrap();
        let layout = r#"[{"id":7,"name":"Vocal","type":"Audio","regions":[]},{"id":9,"name":"Keys","type":"Midi","regions":[]}]"#;
        let mut document =
            ProjectDocument::from_layout_json("Roundtrip", 120.0, 48_000.0, layout).unwrap();
        document.regions.push(ProjectRegion {
            // Non-sequential id: must survive the round trip.
            id: 41,
            track_id: 7,
            name: "Vox".to_string(),
            path: "tone.wav".to_string(),
            start: 0,
            length: 4_800,
            source_length: 4_800,
            source_sample_rate: 48_000,
            source_offset: 0,
            base_source_offset: 0,
            base_length: 4_800,
            base_start: Some(0),
            muted: false,
            // A locked clip must survive the DAWproject round trip.
            locked: true,
            clip_gain: 0.5,
            // Batch 610: non-default fade shapes (+ lengths)
            // must survive the DAWproject round trip.
            fade_in_samples: 1_200,
            fade_out_samples: 2_400,
            fade_in_shape: 3,
            fade_out_shape: 1,
            // A non-default warp ratio must survive the
            // round trip even though this clip's timeline
            // length, source span, and warp anchors all
            // have slope 1 (no rate/length derivation can
            // recover the ratio; the plain region below
            // stays unwarped and attribute-free).
            warp_ratio: 1.25,
            pitch_preserve_warp: true,
            pitch_semitones: 0.0,
            // A reversed, repeated clip must survive the
            // DAWproject round trip (the plain region below
            // stays forward / single-pass and attribute-free).
            reverse: true,
            loop_count: 3,
            sync_group: 0,
            processing_history: Vec::new(),
            range_edits: Vec::new(),
            audio_note_segments: Vec::new(),
        });
        // A plain forward, single-pass region on the second
        // track: it must export without the custom clip
        // attributes and import back with the defaults.
        document.regions.push(ProjectRegion {
            // Non-sequential id: must survive the round trip.
            id: 97,
            track_id: 9,
            name: "Plain".to_string(),
            path: "tone.wav".to_string(),
            start: 9_600,
            length: 4_800,
            source_length: 4_800,
            source_sample_rate: 48_000,
            source_offset: 0,
            base_source_offset: 0,
            base_length: 4_800,
            base_start: Some(9_600),
            muted: false,
            locked: false,
            clip_gain: 1.0,
            fade_in_samples: 0,
            fade_out_samples: 0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: false,
            pitch_semitones: 0.0,
            reverse: false,
            loop_count: 1,
            sync_group: 0,
            processing_history: Vec::new(),
            range_edits: Vec::new(),
            audio_note_segments: Vec::new(),
        });
        document.warp_markers = vec![
            WarpMarkerContract {
                marker_id: "w0".to_string(),
                region_id: 41,
                source_sample: 0,
                timeline_sample: 0,
                algorithm: "linear-anchor-map".to_string(),
                pitch_semitones: 0.0,
                transient: false,
                analysis_generation: 0,
                cache_generation: 0,
            },
            WarpMarkerContract {
                marker_id: "w1".to_string(),
                region_id: 41,
                source_sample: 2_400,
                timeline_sample: 2_400,
                algorithm: "linear-anchor-map".to_string(),
                pitch_semitones: 0.0,
                transient: false,
                analysis_generation: 0,
                cache_generation: 0,
            },
        ];
        document.midi_notes = vec![note(9, 64, 4_800), note(9, 60, 0)];
        // Batch 462: notation authorship rides the DAWproject note
        // (voice 3 + grace on the later note; the plain note must
        // stay attribute-free for byte stability).
        document.midi_notes[0].voice = 2;
        document.midi_notes[0].grace = true;
        // Batch 506: the remaining authored marks ride along too
        // (end roles on the plain note).
        document.midi_notes[0].fermata = true;
        document.midi_notes[0].breath = true;
        document.midi_notes[0].slur_start = true;
        document.midi_notes[0].hairpin = 1;
        document.midi_notes[0].ottava = 1;
        document.midi_notes[1].slur_end = true;
        document.midi_notes[1].hairpin = 2;
        document.midi_notes[1].ottava = 4;
        // Batch 513: ornament marks ride along too.
        document.midi_notes[0].ornament = 2;
        document.midi_notes[1].ornament = 5;
        // Batch 515: arpeggio mark on the authored note only.
        document.midi_notes[0].arpeggio = true;
        // Batch 516: tremolo slashes on the authored note only.
        document.midi_notes[0].tremolo = 2;
        // Batch 517: glissando span across the pair.
        document.midi_notes[0].gliss_start = true;
        document.midi_notes[1].gliss_end = true;
        // Batch 518: cue mark on the authored note only.
        document.midi_notes[0].cue = true;
        // Batch 519: harmonic diamond on the authored note only.
        document.midi_notes[0].harmonic = true;
        // Batch 522: fingering digit on the authored note only.
        document.midi_notes[0].fingering = 3;
        // Batch 526: let-ring mark on the authored note only.
        document.midi_notes[0].let_ring = true;
        // Batch 531: slash head on the authored note only.
        document.midi_notes[0].slash_head = true;
        // Batch 532: string number on the authored note only.
        document.midi_notes[0].string_number = 4;
        // Batch 533: parenthesized mark on the authored note only.
        document.midi_notes[0].parenthesized = true;
        // Batch 566: volta ending role on the authored note only.
        document.midi_notes[0].volta = 1;
        document.midi_notes[1].volta = 2;
        // Batch 584: the enabled transport cycle rides along
        // too (beats 4..12 at the fixture's 120 bpm / 48 kHz).
        document.cycle_start_sample = 96_000;
        document.cycle_end_sample = 288_000;
        document.cycle_enabled = true;
        // Batch 580: authored repeat sections ride along too.
        document.repeat_sections = vec![
            crate::project_contracts::RepeatSectionContract {
                id: 3,
                start_beat: 4.0,
                end_beat: 12.0,
            },
            crate::project_contracts::RepeatSectionContract {
                id: 7,
                start_beat: 16.0,
                end_beat: 32.0,
            },
        ];
        // Arrangement markers: the authored one carries a color, a
        // range end, and a non-sequential id (all must round-trip);
        // the plain one stays attribute-free on export.
        document.markers = vec![
            MarkerContract {
                id: 4,
                label: "Intro".to_string(),
                beat: 0.0,
                color: "#ff8800".to_string(),
                end_beat: Some(4.0),
            },
            MarkerContract {
                id: 9,
                label: "Verse".to_string(),
                beat: 8.0,
                color: String::new(),
                end_beat: None,
            },
        ];
        document.validate().unwrap();

        let archive = root.join("roundtrip.dawproject");
        let report = export_dawproject_file(&document, &root.join("song.hirari"), &archive)
            .expect("export must succeed");
        assert_eq!(report.audio_clip_count, 2);
        assert_eq!(report.embedded_media_count, 2);

        // The authored marker rides as custom color/endBeat
        // attributes; the plain marker keeps the historical
        // attribute-free byte shape.
        let mut exported_project_xml = String::new();
        ZipArchive::new(File::open(&archive).unwrap())
            .unwrap()
            .by_name("project.xml")
            .unwrap()
            .read_to_string(&mut exported_project_xml)
            .unwrap();
        assert!(
            exported_project_xml.contains(
                "<Marker id=\"marker-4\" time=\"0.000000000\" name=\"Intro\" \
                 color=\"#ff8800\" endBeat=\"4.000000000\"/>"
            ),
            "authored marker attributes must export: {exported_project_xml}"
        );
        assert!(
            exported_project_xml
                .contains("<Marker id=\"marker-9\" time=\"8.000000000\" name=\"Verse\"/>"),
            "plain marker must stay attribute-free: {exported_project_xml}"
        );
        // The reversed, repeated clip rides as custom
        // reverse/loopCount attributes right after its lock
        // attribute; the plain clip omits both, so exactly one
        // occurrence of each may appear in the whole document.
        assert!(
            exported_project_xml.contains("locked=\"true\" reverse=\"true\" loopCount=\"3\""),
            "reversed/looped clip attributes must export: {exported_project_xml}"
        );
        assert_eq!(
            exported_project_xml.matches("reverse=").count(),
            1,
            "only the authored clip may carry reverse: {exported_project_xml}"
        );
        assert_eq!(
            exported_project_xml.matches("loopCount=").count(),
            1,
            "only the authored clip may carry loopCount: {exported_project_xml}"
        );
        // The authored clip's source span (4800) cannot be
        // re-derived from its last warp anchor (2400), so it
        // rides as a custom sourceLength in seconds; the plain
        // clip's span is exactly its timeline-derived length and
        // it stays attribute-free.
        assert!(
            exported_project_xml.contains("loopCount=\"3\" sourceLength=\"0.100000000\""),
            "non-derivable sourceLength must export: {exported_project_xml}"
        );
        assert_eq!(
            exported_project_xml.matches("sourceLength=").count(),
            1,
            "only the authored clip may carry sourceLength: {exported_project_xml}"
        );
        // The authored clip's non-default warp ratio rides
        // as a custom warpRatio attribute right after its
        // sourceLength; the plain clip (ratio 1.0) omits it,
        // so exactly one occurrence may appear in the whole
        // document.
        assert!(
            exported_project_xml.contains("sourceLength=\"0.100000000\" warpRatio=\"1.250000000\""),
            "non-default warpRatio must export: {exported_project_xml}"
        );
        assert_eq!(
            exported_project_xml.matches("warpRatio=").count(),
            1,
            "only the authored clip may carry warpRatio: {exported_project_xml}"
        );
        // The standard Clip id carries each region id verbatim
        // (non-sequential here), so the ids survive re-import.
        assert!(
            exported_project_xml.contains("<Clip id=\"clip-41\" name=\"Vox\""),
            "authored clip id must export: {exported_project_xml}"
        );
        assert!(
            exported_project_xml.contains("<Clip id=\"clip-97\" name=\"Plain\""),
            "plain clip id must export: {exported_project_xml}"
        );
        assert_eq!(
            exported_project_xml.matches("<Clip id=\"clip-").count(),
            2,
            "only the two audio clips may carry a clip id: {exported_project_xml}"
        );

        let destination = root.join("imported.hirari");
        let report = import_dawproject_file(&archive, &destination, 48_000.0)
            .expect("the exported archive must import");
        assert_eq!(report.track_count, 2);
        assert_eq!(report.audio_clip_count, 2);

        let loaded = ProjectDocument::load(destination.to_str().unwrap()).unwrap();
        let track_names: Vec<&str> = loaded
            .tracks
            .iter()
            .map(|track| track.name.as_str())
            .collect();
        assert_eq!(track_names, vec!["Vocal", "Keys"]);
        assert_eq!(loaded.regions.len(), 2);
        let region = &loaded.regions[0];
        assert_eq!(region.id, 41, "non-sequential clip id must round-trip: {region:?}");
        assert_eq!(region.track_id, loaded.tracks[0].id);
        assert_eq!(region.start, 0);
        assert_eq!(region.length, 4_800);
        assert!((region.clip_gain - 0.5).abs() < 1e-6);
        assert_eq!(region.fade_in_samples, 1_200);
        assert_eq!(region.fade_out_samples, 2_400);
        assert_eq!(region.fade_in_shape, 3, "fade-in shape must round-trip: {region:?}");
        assert_eq!(region.fade_out_shape, 1, "fade-out shape must round-trip: {region:?}");
        assert!(region.locked, "clip lock must round-trip: {region:?}");
        assert!(region.reverse, "clip reverse must round-trip: {region:?}");
        assert_eq!(region.loop_count, 3, "clip loop count must round-trip: {region:?}");
        assert_eq!(
            region.length, 4_800,
            "loop repeats must not fold into the single-pass length: {region:?}"
        );
        assert_eq!(
            region.source_length, 4_800,
            "source length beyond the last warp anchor must round-trip: {region:?}"
        );
        assert!(
            (region.warp_ratio - 1.25).abs() < 1e-9,
            "non-default warp ratio must round-trip: {region:?}"
        );
        let plain_region = loaded
            .regions
            .iter()
            .find(|candidate| candidate.name == "Plain")
            .expect("plain region survives the round trip");
        assert_eq!(
            plain_region.id, 97,
            "non-sequential plain clip id must round-trip: {plain_region:?}"
        );
        assert!(
            !plain_region.reverse
                && plain_region.loop_count == 1
                && (plain_region.warp_ratio - 1.0).abs() < 1e-9,
            "plain region must import with the forward/single-pass/unwarped defaults: {plain_region:?}"
        );
        assert_eq!(
            plain_region.source_length, 4_800,
            "plain source length must round-trip through the timeline derivation: {plain_region:?}"
        );
        assert_eq!(loaded.warp_markers.len(), 2);
        assert!(loaded
            .warp_markers
            .iter()
            .all(|marker| marker.region_id == region.id));
        let pitches: Vec<u8> = loaded.midi_notes.iter().map(|note| note.pitch).collect();
        assert_eq!(pitches, vec![60, 64]);
        let authored = loaded
            .midi_notes
            .iter()
            .find(|note| note.pitch == 64)
            .expect("authored note survives the round trip");
        assert_eq!(authored.voice, 2, "voice 3 must round-trip: {authored:?}");
        assert!(authored.grace, "grace must round-trip: {authored:?}");
        assert!(authored.fermata, "fermata must round-trip: {authored:?}");
        assert!(authored.breath, "breath must round-trip: {authored:?}");
        assert!(authored.slur_start && !authored.slur_end);
        assert_eq!(authored.hairpin, 1);
        assert_eq!(authored.ottava, 1);
        assert_eq!(authored.ornament, 2, "ornament must round-trip: {authored:?}");
        assert!(authored.arpeggio, "arpeggio must round-trip: {authored:?}");
        assert_eq!(authored.tremolo, 2, "tremolo must round-trip: {authored:?}");
        assert!(authored.gliss_start && !authored.gliss_end);
        assert!(authored.cue, "cue must round-trip: {authored:?}");
        assert!(authored.harmonic, "harmonic must round-trip: {authored:?}");
        assert_eq!(authored.fingering, 3, "fingering must round-trip: {authored:?}");
        assert!(authored.let_ring, "let-ring must round-trip: {authored:?}");
        assert!(authored.slash_head, "slash head must round-trip: {authored:?}");
        assert_eq!(authored.string_number, 4, "string number must round-trip: {authored:?}");
        assert!(authored.parenthesized, "parenthesized must round-trip: {authored:?}");
        assert_eq!(authored.volta, 1, "volta must round-trip: {authored:?}");
        let plain = loaded
            .midi_notes
            .iter()
            .find(|note| note.pitch == 60)
            .expect("plain note survives the round trip");
        assert_eq!(plain.voice, 0);
        assert!(!plain.grace);
        assert!(!plain.fermata && !plain.breath);
        assert!(plain.slur_end && !plain.slur_start);
        assert_eq!(plain.hairpin, 2);
        assert_eq!(plain.ottava, 4);
        assert_eq!(plain.ornament, 5, "ornament must round-trip: {plain:?}");
        assert!(!plain.arpeggio, "plain note stays arpeggio-free: {plain:?}");
        assert_eq!(plain.tremolo, 0, "plain note stays tremolo-free: {plain:?}");
        assert!(plain.gliss_end && !plain.gliss_start);
        assert!(!plain.cue, "plain note stays cue-free: {plain:?}");
        assert!(!plain.harmonic, "plain note stays harmonic-free: {plain:?}");
        assert_eq!(plain.fingering, 0, "plain note stays fingering-free: {plain:?}");
        assert!(!plain.let_ring, "plain note stays let-ring-free: {plain:?}");
        assert!(!plain.slash_head, "plain note stays slash-free: {plain:?}");
        assert_eq!(plain.string_number, 0, "plain note stays string-free: {plain:?}");
        assert!(!plain.parenthesized, "plain note stays paren-free: {plain:?}");
        assert_eq!(plain.volta, 2, "second ending must round-trip: {plain:?}");
        assert_eq!(
            loaded.markers,
            vec![
                MarkerContract {
                    id: 4,
                    label: "Intro".to_string(),
                    beat: 0.0,
                    color: "#ff8800".to_string(),
                    end_beat: Some(4.0),
                },
                MarkerContract {
                    id: 9,
                    label: "Verse".to_string(),
                    beat: 8.0,
                    color: String::new(),
                    end_beat: None,
                },
            ],
            "marker ids, colors, and range ends must round-trip"
        );
        assert!(loaded.cycle_enabled, "cycle must round-trip: {loaded:?}");
        assert_eq!(loaded.cycle_start_sample, 96_000, "cycle start must round-trip");
        assert_eq!(loaded.cycle_end_sample, 288_000, "cycle end must round-trip");
        assert_eq!(
            loaded.repeat_sections,
            vec![
                crate::project_contracts::RepeatSectionContract {
                    id: 3,
                    start_beat: 4.0,
                    end_beat: 12.0,
                },
                crate::project_contracts::RepeatSectionContract {
                    id: 7,
                    start_beat: 16.0,
                    end_beat: 32.0,
                },
            ],
            "authored repeat sections must round-trip with ids"
        );

        // Second cycle must be a fixed point: exporting the imported
        // document and importing that again changes nothing further.
        let archive2 = root.join("second.dawproject");
        export_dawproject_file(&loaded, &destination, &archive2).unwrap();
        let destination2 = root.join("imported2.hirari");
        import_dawproject_file(&archive2, &destination2, 48_000.0).unwrap();
        let loaded2 = ProjectDocument::load(destination2.to_str().unwrap()).unwrap();
        assert_eq!(
            loaded2.markers, loaded.markers,
            "markers must be unchanged by the second cycle"
        );
        let authored2 = loaded2
            .regions
            .iter()
            .find(|candidate| candidate.name == "Vox")
            .expect("authored region survives the second cycle");
        assert_eq!(
            authored2.id, 41,
            "authored clip id must be unchanged by the second cycle: {authored2:?}"
        );
        assert!(
            authored2.reverse && authored2.loop_count == 3,
            "reversed/looped clip must be unchanged by the second cycle: {authored2:?}"
        );
        assert_eq!(
            authored2.source_length, 4_800,
            "authored source length must be unchanged by the second cycle: {authored2:?}"
        );
        assert!(
            (authored2.warp_ratio - 1.25).abs() < 1e-9,
            "authored warp ratio must be unchanged by the second cycle: {authored2:?}"
        );
        let plain2 = loaded2
            .regions
            .iter()
            .find(|candidate| candidate.name == "Plain")
            .expect("plain region survives the second cycle");
        assert_eq!(
            plain2.id, 97,
            "plain clip id must be unchanged by the second cycle: {plain2:?}"
        );
        assert!(
            !plain2.reverse
                && plain2.loop_count == 1
                && (plain2.warp_ratio - 1.0).abs() < 1e-9,
            "plain region must stay forward/single-pass/unwarped in the second cycle: {plain2:?}"
        );
        assert_eq!(
            plain2.source_length, 4_800,
            "plain source length must be unchanged by the second cycle: {plain2:?}"
        );
        let archive3 = root.join("third.dawproject");
        export_dawproject_file(&loaded2, &destination2, &archive3).unwrap();
        assert_eq!(
            fs::read(&archive2).unwrap(),
            fs::read(&archive3).unwrap(),
            "DAWproject export/import must reach a byte-stable fixed point"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn export_import_round_trip_preserves_trimmed_source_length() {
        // A trimmed, warped clip whose source span (4800 from
        // offset 1200) matches neither derivation: the last warp
        // anchor would give 3600 - 1200 = 2400 and the timeline
        // length would give 2400, so the span must ride as the
        // custom sourceLength and survive both cycles. The plain
        // clip's span equals its timeline-derived length, so it
        // exports in the conventional attribute-free form and
        // still round-trips.
        let root = std::env::temp_dir().join(format!(
            "hirari-dawproject-source-length-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("tone.wav"), wav_bytes(9_600)).unwrap();
        let layout = r#"[{"id":7,"name":"Vocal","type":"Audio","regions":[]}]"#;
        let mut document =
            ProjectDocument::from_layout_json("Trimmed", 120.0, 48_000.0, layout).unwrap();
        document.regions.push(ProjectRegion {
            id: 43,
            track_id: 7,
            name: "Trimmed".to_string(),
            path: "tone.wav".to_string(),
            start: 4_800,
            length: 2_400,
            source_length: 4_800,
            source_sample_rate: 48_000,
            source_offset: 1_200,
            base_source_offset: 1_200,
            base_length: 9_600,
            base_start: Some(4_800),
            muted: false,
            locked: false,
            clip_gain: 1.0,
            fade_in_samples: 0,
            fade_out_samples: 0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: true,
            pitch_semitones: 0.0,
            reverse: false,
            loop_count: 1,
            sync_group: 0,
            processing_history: Vec::new(),
            range_edits: Vec::new(),
            audio_note_segments: Vec::new(),
        });
        document.regions.push(ProjectRegion {
            id: 44,
            track_id: 7,
            name: "Plain".to_string(),
            path: "tone.wav".to_string(),
            start: 9_600,
            length: 2_400,
            source_length: 2_400,
            source_sample_rate: 48_000,
            source_offset: 0,
            base_source_offset: 0,
            base_length: 9_600,
            base_start: Some(9_600),
            muted: false,
            locked: false,
            clip_gain: 1.0,
            fade_in_samples: 0,
            fade_out_samples: 0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: false,
            pitch_semitones: 0.0,
            reverse: false,
            loop_count: 1,
            sync_group: 0,
            processing_history: Vec::new(),
            range_edits: Vec::new(),
            audio_note_segments: Vec::new(),
        });
        document.warp_markers = vec![
            WarpMarkerContract {
                marker_id: "w0".to_string(),
                region_id: 43,
                source_sample: 1_200,
                timeline_sample: 4_800,
                algorithm: "linear-anchor-map".to_string(),
                pitch_semitones: 0.0,
                transient: false,
                analysis_generation: 0,
                cache_generation: 0,
            },
            WarpMarkerContract {
                marker_id: "w1".to_string(),
                region_id: 43,
                source_sample: 3_600,
                timeline_sample: 7_200,
                algorithm: "linear-anchor-map".to_string(),
                pitch_semitones: 0.0,
                transient: false,
                analysis_generation: 0,
                cache_generation: 0,
            },
        ];
        document.validate().unwrap();

        let archive = root.join("trimmed.dawproject");
        let report = export_dawproject_file(&document, &root.join("song.hirari"), &archive)
            .expect("export must succeed");
        assert_eq!(report.audio_clip_count, 2);
        let mut exported_project_xml = String::new();
        ZipArchive::new(File::open(&archive).unwrap())
            .unwrap()
            .by_name("project.xml")
            .unwrap()
            .read_to_string(&mut exported_project_xml)
            .unwrap();
        assert!(
            exported_project_xml.contains("sourceLength=\"0.100000000\""),
            "trimmed source length must export in seconds: {exported_project_xml}"
        );
        assert_eq!(
            exported_project_xml.matches("sourceLength=").count(),
            1,
            "only the trimmed clip may carry sourceLength: {exported_project_xml}"
        );
        assert!(
            !exported_project_xml.contains("sourceLength=\"0.050000000\""),
            "plain clip must keep the conventional form: {exported_project_xml}"
        );

        let destination = root.join("imported.hirari");
        import_dawproject_file(&archive, &destination, 48_000.0)
            .expect("the exported archive must import");
        let loaded = ProjectDocument::load(destination.to_str().unwrap()).unwrap();
        let trimmed = loaded
            .regions
            .iter()
            .find(|candidate| candidate.name == "Trimmed")
            .expect("trimmed region survives the round trip");
        assert_eq!(trimmed.start, 4_800);
        assert_eq!(trimmed.length, 2_400);
        assert_eq!(trimmed.source_offset, 1_200);
        assert_eq!(
            trimmed.source_length, 4_800,
            "trimmed source length must round-trip: {trimmed:?}"
        );
        let plain = loaded
            .regions
            .iter()
            .find(|candidate| candidate.name == "Plain")
            .expect("plain region survives the round trip");
        assert_eq!(plain.source_offset, 0);
        assert_eq!(
            plain.source_length, 2_400,
            "plain source length must round-trip through the derivation: {plain:?}"
        );
        assert_eq!(loaded.warp_markers.len(), 2);
        assert!(loaded
            .warp_markers
            .iter()
            .all(|marker| marker.region_id == trimmed.id));

        // Second cycle must be a fixed point for both spans.
        let archive2 = root.join("second.dawproject");
        export_dawproject_file(&loaded, &destination, &archive2).unwrap();
        let destination2 = root.join("imported2.hirari");
        import_dawproject_file(&archive2, &destination2, 48_000.0).unwrap();
        let loaded2 = ProjectDocument::load(destination2.to_str().unwrap()).unwrap();
        let trimmed2 = loaded2
            .regions
            .iter()
            .find(|candidate| candidate.name == "Trimmed")
            .expect("trimmed region survives the second cycle");
        assert_eq!(
            trimmed2.source_length, 4_800,
            "trimmed source length must be unchanged by the second cycle: {trimmed2:?}"
        );
        assert_eq!(trimmed2.source_offset, 1_200);
        let plain2 = loaded2
            .regions
            .iter()
            .find(|candidate| candidate.name == "Plain")
            .expect("plain region survives the second cycle");
        assert_eq!(
            plain2.source_length, 2_400,
            "plain source length must be unchanged by the second cycle: {plain2:?}"
        );
        let archive3 = root.join("third.dawproject");
        export_dawproject_file(&loaded2, &destination2, &archive3).unwrap();
        assert_eq!(
            fs::read(&archive2).unwrap(),
            fs::read(&archive3).unwrap(),
            "DAWproject export/import must reach a byte-stable fixed point"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn export_import_round_trip_preserves_a_symlinked_region_asset() {
        // The DAWproject seam follows a final-component symlink to a
        // regular file (is_file/File::open): export embeds the target
        // bytes, import extracts them beside the destination project.
        let root = std::env::temp_dir().join(format!(
            "hirari-dawproject-symlink-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let real_wav = root.join("external").join("real.wav");
        fs::create_dir_all(real_wav.parent().unwrap()).unwrap();
        fs::write(&real_wav, wav_bytes(4_800)).unwrap();
        let link = root.join("link.wav");
        std::os::unix::fs::symlink(&real_wav, &link).unwrap();

        let layout = r#"[{"id":7,"name":"Vocal","type":"Audio","regions":[]}]"#;
        let mut document =
            ProjectDocument::from_layout_json("Symlink", 120.0, 48_000.0, layout).unwrap();
        document.regions.push(ProjectRegion {
            id: 1,
            track_id: 7,
            name: "Vox".to_string(),
            path: link.to_string_lossy().into_owned(),
            start: 0,
            length: 4_800,
            source_length: 4_800,
            source_sample_rate: 48_000,
            source_offset: 0,
            base_source_offset: 0,
            base_length: 4_800,
            base_start: Some(0),
            muted: false,
            locked: false,
            clip_gain: 1.0,
            fade_in_samples: 0,
            fade_out_samples: 0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: false,
            pitch_semitones: 0.0,
            reverse: false,
            loop_count: 1,
            sync_group: 0,
            processing_history: Vec::new(),
            range_edits: Vec::new(),
            audio_note_segments: Vec::new(),
        });
        document.validate().unwrap();

        let archive = root.join("symlink.dawproject");
        let report = export_dawproject_file(&document, &root.join("song.hirari"), &archive)
            .expect("export of a symlinked region must succeed");
        assert_eq!(report.embedded_media_count, 1);

        let destination = root.join("imported.hirari");
        import_dawproject_file(&archive, &destination, 48_000.0)
            .expect("the exported archive must import");
        let loaded = ProjectDocument::load(destination.to_str().unwrap()).unwrap();
        assert_eq!(loaded.regions.len(), 1);
        let media_path = root.join(&loaded.regions[0].path);
        assert_eq!(
            fs::read(&media_path).unwrap(),
            fs::read(&real_wav).unwrap(),
            "imported media must hold the symlink target's bytes"
        );

        // A broken symlink is refused promptly, naming the asset.
        let broken_link = root.join("broken.wav");
        std::os::unix::fs::symlink(root.join("external").join("gone.wav"), &broken_link)
            .unwrap();
        document.regions[0].path = broken_link.to_string_lossy().into_owned();
        let error = export_dawproject_file(
            &document,
            &root.join("song.hirari"),
            &root.join("broken.dawproject"),
        )
        .expect_err("export of a broken symlink must refuse");
        assert!(
            error.to_string().contains("broken.wav"),
            "the refusal must name the broken asset: {error}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    fn dawproject_fixture_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-dawproject-escape-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn document_with_region_path(path: String) -> ProjectDocument {
        let layout = r#"[{"id":7,"name":"Vocal","type":"Audio","regions":[]}]"#;
        let mut document =
            ProjectDocument::from_layout_json("Escape", 120.0, 48_000.0, layout).unwrap();
        document.regions.push(ProjectRegion {
            id: 1,
            track_id: 7,
            name: "Vox".to_string(),
            path,
            start: 0,
            length: 4_800,
            source_length: 4_800,
            source_sample_rate: 48_000,
            source_offset: 0,
            base_source_offset: 0,
            base_length: 4_800,
            base_start: Some(0),
            muted: false,
            locked: false,
            clip_gain: 1.0,
            fade_in_samples: 0,
            fade_out_samples: 0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: false,
            pitch_semitones: 0.0,
            reverse: false,
            loop_count: 1,
            sync_group: 0,
            processing_history: Vec::new(),
            range_edits: Vec::new(),
            audio_note_segments: Vec::new(),
        });
        document.validate().unwrap();
        document
    }

    #[cfg(unix)]
    #[test]
    fn relative_symlink_to_external_file_is_refused_at_export() {
        // Mirrors the native save gate: a relative stored path whose
        // canonical target leaves the project directory must not be
        // embedded, even though the link itself sits inside it.
        let root = dawproject_fixture_dir("external");
        let project_dir = root.join("proj");
        fs::create_dir_all(&project_dir).unwrap();
        let real_wav = root.join("external").join("real.wav");
        fs::create_dir_all(real_wav.parent().unwrap()).unwrap();
        fs::write(&real_wav, wav_bytes(4_800)).unwrap();
        std::os::unix::fs::symlink(&real_wav, project_dir.join("link.wav")).unwrap();

        let document = document_with_region_path("link.wav".to_string());
        let archive = root.join("escape.dawproject");
        let error = export_dawproject_file(&document, &project_dir.join("song.hirari"), &archive)
            .expect_err("export of a relative symlink escaping the project must refuse");
        let message = error.to_string();
        assert!(
            message.contains("escapes the project directory") && message.contains("link.wav"),
            "the refusal must name the escaping asset: {message}"
        );
        assert!(!archive.exists(), "no archive may be published on refusal");

        // A broken relative symlink is still reported as missing media,
        // naming the asset (followed metadata cannot resolve at all).
        std::os::unix::fs::symlink(
            root.join("external").join("gone.wav"),
            project_dir.join("broken.wav"),
        )
        .unwrap();
        let document = document_with_region_path("broken.wav".to_string());
        let error = export_dawproject_file(
            &document,
            &project_dir.join("song.hirari"),
            &root.join("broken.dawproject"),
        )
        .expect_err("export of a broken relative symlink must refuse");
        assert!(
            error.to_string().contains("broken.wav"),
            "the refusal must name the broken asset: {error}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn relative_symlink_to_internal_file_uses_resolved_target_extension() {
        // Chosen extension semantics: the resolved target is the truth.
        // `link.flac` -> internal `real.wav` (real WAV bytes) is followed
        // and embedded under the target's `.wav` extension, never under
        // the link's misleading `.flac`.
        let root = dawproject_fixture_dir("internal-ext");
        let project_dir = root.join("proj");
        let real_wav = project_dir.join("audio").join("real.wav");
        fs::create_dir_all(real_wav.parent().unwrap()).unwrap();
        fs::write(&real_wav, wav_bytes(4_800)).unwrap();
        std::os::unix::fs::symlink(&real_wav, project_dir.join("link.flac")).unwrap();

        let document = document_with_region_path("link.flac".to_string());
        let archive = root.join("internal.dawproject");
        let report =
            export_dawproject_file(&document, &project_dir.join("song.hirari"), &archive)
                .expect("export of an in-project symlink must succeed");
        assert_eq!(report.embedded_media_count, 1);

        let mut zip = zip::ZipArchive::new(File::open(&archive).unwrap()).unwrap();
        let names: Vec<String> = (0..zip.len())
            .map(|index| zip.by_index(index).unwrap().name().unwrap_or_default().into_owned())
            .collect();
        assert!(
            names.iter().any(|name| name.ends_with(".wav")),
            "embedded media must carry the resolved target extension: {names:?}"
        );
        assert!(
            !names.iter().any(|name| name.ends_with(".flac")),
            "embedded media must not carry the link extension: {names:?}"
        );

        let destination = root.join("imported.hirari");
        import_dawproject_file(&archive, &destination, 48_000.0)
            .expect("the exported archive must import");
        let loaded = ProjectDocument::load(destination.to_str().unwrap()).unwrap();
        assert_eq!(loaded.regions.len(), 1);
        let media_path = root.join(&loaded.regions[0].path);
        assert_eq!(
            fs::read(&media_path).unwrap(),
            fs::read(&real_wav).unwrap(),
            "imported media must hold the symlink target's bytes"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_intermediate_root_spelling_accepts_inside_and_refuses_outside() {
        // Mirrors the archive seam: root spelling `ghost/../proj`
        // (no `ghost`) makes kernel stat/realpath fail on both the
        // root and the resolved spelling, even though the lexical
        // targets exist. Containment must be decided on
        // canonical-equivalent spellings instead of refusing.
        let root = dawproject_fixture_dir("rootspell");
        let project_dir = root.join("proj");
        fs::create_dir_all(&project_dir).unwrap();
        fs::write(project_dir.join("tone.wav"), wav_bytes(4_800)).unwrap();
        fs::write(root.join("outside.wav"), wav_bytes(4_800)).unwrap();
        let ghost_source_project = root
            .join("ghost")
            .join("..")
            .join("proj")
            .join("song.hirari");
        let ghost_root = root.join("ghost").join("..").join("proj");

        // Export level (document validation blanket-refuses relative
        // `..` stored paths, so the exportable spelling is plain):
        // a plain in-project path under a missing-intermediate root
        // exports instead of refusing.
        let document = document_with_region_path("tone.wav".to_string());
        let report = export_dawproject_file(
            &document,
            &ghost_source_project,
            &root.join("inside.dawproject"),
        )
        .expect("export via a missing-intermediate root must succeed in-project");
        assert_eq!(report.embedded_media_count, 1);

        // Export level, genuinely missing target under the same root
        // spelling: still refused as named missing media.
        let document = document_with_region_path("gone.wav".to_string());
        let error = export_dawproject_file(
            &document,
            &ghost_source_project,
            &root.join("gone.dawproject"),
        )
        .expect_err("export of missing media must refuse");
        let message = error.to_string();
        assert!(
            message.contains("missing") && message.contains("gone.wav"),
            "the refusal must name the missing asset: {message}"
        );

        // Export level, absolute stored path: unchanged, allowed
        // wherever it points under any root spelling.
        let document = document_with_region_path(
            root.join("outside.wav").to_string_lossy().into_owned(),
        );
        let report = export_dawproject_file(
            &document,
            &ghost_source_project,
            &root.join("absolute.dawproject"),
        )
        .expect("absolute media must export under any root spelling");
        assert_eq!(report.embedded_media_count, 1);

        // Seam level, `..` in the stored path (unreachable through
        // export's document validation): resolving back inside the
        // canonical-equivalent root is accepted and returns the
        // canonical target.
        let mut region = document_with_region_path("tone.wav".to_string()).regions[0].clone();
        region.path = "../proj/tone.wav".to_string();
        let resolved = resolve_region_path(&ghost_root, &region)
            .expect("in-project `..` path via a missing-intermediate root must resolve");
        assert_eq!(
            resolved,
            fs::canonicalize(project_dir.join("tone.wav")).unwrap()
        );

        // Seam level, `..` resolving outside the canonical-equivalent
        // root: refused by name.
        region.path = "../outside.wav".to_string();
        let error = resolve_region_path(&ghost_root, &region)
            .expect_err("escaping `..` path via a missing-intermediate root must refuse");
        let message = error.to_string();
        assert!(
            message.contains("escapes the project directory") && message.contains("outside.wav"),
            "the refusal must name the escaping asset: {message}"
        );

        // Seam level, genuinely missing target: still named missing.
        region.path = "../proj/gone.wav".to_string();
        let error = resolve_region_path(&ghost_root, &region)
            .expect_err("missing `..` path via a missing-intermediate root must refuse");
        let message = error.to_string();
        assert!(
            message.contains("missing") && message.contains("gone.wav"),
            "the refusal must name the missing asset: {message}"
        );

        let _ = fs::remove_dir_all(&root);
    }
}
