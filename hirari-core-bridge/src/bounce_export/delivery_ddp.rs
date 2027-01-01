//! DDP image manifest sidecar writer for ranged CD track markers.

use super::{DdpImageManifest, DdpTrack};
use crate::advanced_export_engine::NamedExportRange;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

fn ddp_clean_text(text: &str, max: usize) -> String {
    text.chars()
        .filter(|character| !character.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn ddp_sector(sample: u64, sample_rate: u32) -> Option<u64> {
    if sample_rate == 0 {
        return None;
    }
    let frames = (sample as f64 / f64::from(sample_rate) * 75.0).round();
    (frames.is_finite() && frames >= 0.0 && frames <= u64::MAX as f64).then_some(frames as u64)
}

fn ddp_temp_sibling(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("master.ddp-manifest.json");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    path.with_file_name(format!(".{name}.ddp-{}-{stamp}.tmp", std::process::id()))
}

/// Builds a CD-track DDP image manifest from ranged markers at 44.1 kHz.
/// Overlapping ranges are skipped so the manifest stays contiguous and valid.
pub fn build_ddp_manifest(
    album_title: &str,
    catalog_number: &str,
    performer: &str,
    ranges: &[NamedExportRange],
    sample_rate: u32,
) -> Option<DdpImageManifest> {
    if sample_rate != 44_100 {
        return None;
    }
    let album_title = ddp_clean_text(album_title, 256);
    let catalog_number = ddp_clean_text(catalog_number, 64);
    let performer = ddp_clean_text(performer, 256);
    if album_title.is_empty() {
        return None;
    }
    let mut ordered: Vec<&NamedExportRange> = ranges
        .iter()
        .filter(|range| range.end_sample > range.start_sample)
        .collect();
    ordered.sort_by_key(|range| (range.start_sample, range.end_sample, range.id));
    let mut tracks = Vec::new();
    let mut previous_end = 0u64;
    for range in ordered {
        if tracks.len() >= 99 {
            break;
        }
        let start_sector = ddp_sector(range.start_sample, sample_rate)?;
        let end_sector = ddp_sector(range.end_sample, sample_rate)?;
        if end_sector <= start_sector || start_sector < previous_end {
            continue;
        }
        let title = ddp_clean_text(&range.name, 256);
        if title.is_empty() {
            continue;
        }
        tracks.push(DdpTrack {
            number: (tracks.len() + 1) as u16,
            title,
            performer: performer.clone(),
            start_sector,
            length_sectors: end_sector - start_sector,
            isrc: None,
        });
        previous_end = end_sector;
    }
    let manifest = DdpImageManifest {
        album_title,
        catalog_number,
        tracks,
    };
    manifest.validate().then_some(manifest)
}

/// Writes the DDP image manifest JSON atomically through a sibling temporary
/// file.
pub fn write_ddp_manifest(
    path: &Path,
    manifest: &DdpImageManifest,
) -> Result<usize, &'static str> {
    let json = manifest.to_json().map_err(|_| "invalid_ddp_manifest")?;
    let temp = ddp_temp_sibling(path);
    let write_result = (|| -> std::io::Result<()> {
        let mut out = OpenOptions::new().write(true).create_new(true).open(&temp)?;
        out.write_all(json.as_bytes())?;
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
    Ok(json.len())
}
