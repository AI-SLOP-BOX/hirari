//! Self-contained CD delivery package writer: master WAV copy, raw PCM
//! image, CUE sheet and DDP manifest JSON in one destination folder.

use super::{
    build_ddp_manifest, write_cd_cue_sheet, write_cd_raw_image_from_wav, write_ddp_manifest,
};
use crate::advanced_export_engine::NamedExportRange;
use std::fs;
use std::path::{Path, PathBuf};

pub struct DdpDeliveryPackageSummary {
    pub tracks: usize,
    pub manifest_bytes: usize,
    pub cue_bytes: usize,
    pub image_sectors: u64,
    pub image_bytes: u64,
    pub master_bytes: u64,
}

fn package_temp_sibling(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("master.wav");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    path.with_file_name(format!(".{name}.pkg-{}-{stamp}.tmp", std::process::id()))
}

/// Writes a self-contained CD delivery package into `directory`:
/// `master.wav` (byte copy of `wav_path`), `image.bin` (2352-byte raw CD
/// sectors), `tracks.cue` (referencing `master.wav`) and `manifest.json`.
/// Requires a 44.1 kHz project with at least one ranged marker and a
/// Red Book-compatible stereo 16-bit PCM WAV source.
pub fn write_ddp_delivery_package(
    directory: &Path,
    wav_path: &Path,
    album_title: &str,
    catalog_number: &str,
    performer: &str,
    ranges: &[NamedExportRange],
    sample_rate: u32,
) -> Result<DdpDeliveryPackageSummary, &'static str> {
    if sample_rate != 44_100 {
        return Err("cd_sample_rate_required");
    }
    let manifest = build_ddp_manifest(album_title, catalog_number, performer, ranges, sample_rate)
        .ok_or("invalid_ddp_manifest")?;
    let created_directory = !directory.exists();
    fs::create_dir_all(directory).map_err(|_| "io_failed")?;
    let rollback = |created: bool| {
        if created {
            let _ = fs::remove_dir(directory);
        }
    };
    let image_path = directory.join("image.bin");
    let (image_sectors, image_bytes) = match write_cd_raw_image_from_wav(wav_path, &image_path) {
        Ok(result) => result,
        Err(code) => {
            rollback(created_directory);
            return Err(code);
        }
    };
    let master_path = directory.join("master.wav");
    let source = fs::canonicalize(wav_path).map_err(|_| "io_failed")?;
    let destination = fs::canonicalize(&master_path).unwrap_or_else(|_| master_path.clone());
    if source != destination {
        let temp = package_temp_sibling(&master_path);
        let copy_result = fs::copy(&source, &temp)
            .map_err(|_| "io_failed")
            .and_then(|_| fs::rename(&temp, &master_path).map_err(|_| "io_failed"));
        if let Err(code) = copy_result {
            let _ = fs::remove_file(&temp);
            return Err(code);
        }
    }
    let cue_bytes = match write_cd_cue_sheet(&directory.join("tracks.cue"), "master.wav", ranges, sample_rate) {
        Ok(bytes) => bytes,
        Err(code) => return Err(code),
    };
    let manifest_bytes = match write_ddp_manifest(&directory.join("manifest.json"), &manifest) {
        Ok(bytes) => bytes,
        Err(code) => return Err(code),
    };
    let master_bytes = fs::metadata(&master_path).map_err(|_| "io_failed")?.len();
    Ok(DdpDeliveryPackageSummary {
        tracks: manifest.tracks.len(),
        manifest_bytes,
        cue_bytes,
        image_sectors,
        image_bytes,
        master_bytes,
    })
}
