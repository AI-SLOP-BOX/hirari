//! Red Book style CUE sheet encoding for ranged export markers.

use crate::advanced_export_engine::NamedExportRange;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

fn cue_clean_text(text: &str, max: usize) -> String {
    text.chars()
        .filter(|character| !character.is_control())
        .map(|character| if character == '"' { '\'' } else { character })
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn cue_time(sample: u64, sample_rate: u32) -> Option<String> {
    if sample_rate == 0 {
        return None;
    }
    let frames = (sample as f64 / f64::from(sample_rate) * 75.0).round();
    if !frames.is_finite() || frames < 0.0 || frames > 99.0 * 60.0 * 75.0 - 1.0 {
        return None;
    }
    let frames = frames as u64;
    let minutes = frames / (75 * 60);
    let seconds = (frames / 75) % 60;
    let frames = frames % 75;
    Some(format!("{minutes:02}:{seconds:02}:{frames:02}"))
}

/// Encodes ranged markers as a CUE sheet referencing one continuous audio
/// file. Ranges are sorted by start sample; invalid/empty ranges are skipped
/// and at most 99 tracks are emitted. Returns `None` for an empty result,
/// an invalid audio filename, or an unsupported frame time.
pub fn encode_cd_cue_sheet(
    audio_filename: &str,
    ranges: &[NamedExportRange],
    sample_rate: u32,
) -> Option<String> {
    let audio_filename = audio_filename.trim();
    if audio_filename.is_empty()
        || audio_filename.len() > 256
        || audio_filename.contains('\0')
        || audio_filename.contains('\n')
        || audio_filename.contains('\r')
        || audio_filename.contains('"')
    {
        return None;
    }
    let mut ordered: Vec<&NamedExportRange> = ranges
        .iter()
        .filter(|range| range.end_sample > range.start_sample && range.name.trim().len() <= 256)
        .collect();
    ordered.sort_by_key(|range| (range.start_sample, range.end_sample, range.id));
    ordered.dedup_by_key(|range| range.start_sample);
    if ordered.is_empty() {
        return None;
    }
    let mut cue = format!("FILE \"{audio_filename}\" WAVE\n");
    let mut tracks = 0usize;
    for range in ordered.into_iter().take(99) {
        let Some(time) = cue_time(range.start_sample, sample_rate) else {
            return None;
        };
        let title = cue_clean_text(&range.name, 128);
        let title = if title.is_empty() {
            format!("Track {:02}", tracks + 1)
        } else {
            title
        };
        tracks += 1;
        cue.push_str(&format!(
            "  TRACK {:02} AUDIO\n    TITLE \"{title}\"\n    INDEX 01 {time}\n",
            tracks
        ));
    }
    Some(cue)
}

fn cue_temp_sibling(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("mix.cue");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    path.with_file_name(format!(".{name}.cue-{}-{stamp}.tmp", std::process::id()))
}

/// Writes a CUE sheet atomically through a sibling temporary file.
pub fn write_cd_cue_sheet(
    path: &Path,
    audio_filename: &str,
    ranges: &[NamedExportRange],
    sample_rate: u32,
) -> Result<usize, &'static str> {
    let Some(cue) = encode_cd_cue_sheet(audio_filename, ranges, sample_rate) else {
        return Err("invalid_cue_sheet");
    };
    let temp = cue_temp_sibling(path);
    let write_result = (|| -> std::io::Result<()> {
        let mut out = OpenOptions::new().write(true).create_new(true).open(&temp)?;
        out.write_all(cue.as_bytes())?;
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
    Ok(cue.len())
}
