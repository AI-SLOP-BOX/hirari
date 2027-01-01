impl HirariCore {
    /// Writes a self-contained CD delivery package folder from the project's
    /// ranged markers and a 44.1 kHz stereo 16-bit PCM master WAV: master.wav,
    /// image.bin (2352-byte sectors), tracks.cue and manifest.json. Returns
    /// stable error codes for invalid paths, configuration problems or I/O.
    pub fn export_ddp_package_json(
        &self,
        directory: &str,
        wav_path: &str,
        album_title: &str,
        catalog_number: &str,
        performer: &str,
    ) -> String {
        if directory.trim().is_empty()
            || wav_path.trim().is_empty()
            || directory.contains('\0')
            || wav_path.contains('\0')
        {
            return serde_json::json!({"ok": false, "code": "invalid_path"}).to_string();
        }
        let sample_rate = self.get_sample_rate().round().max(1.0) as u32;
        if sample_rate != 44_100 {
            return serde_json::json!({"ok": false, "code": "cd_sample_rate_required"})
                .to_string();
        }
        let ranges = self.cycle_marker_export_ranges();
        if ranges.is_empty() {
            return serde_json::json!({"ok": false, "code": "no_ranged_markers"}).to_string();
        }
        match crate::delivery::write_ddp_delivery_package(
            std::path::Path::new(directory),
            std::path::Path::new(wav_path),
            album_title,
            catalog_number,
            performer,
            &ranges,
            sample_rate,
        ) {
            Ok(summary) => serde_json::json!({
                "ok": true,
                "operation": "export_ddp_package",
                "directory": directory,
                "manifest": std::path::Path::new(directory).join("manifest.json").to_string_lossy().into_owned(),
                "cue": std::path::Path::new(directory).join("tracks.cue").to_string_lossy().into_owned(),
                "image": std::path::Path::new(directory).join("image.bin").to_string_lossy().into_owned(),
                "master": std::path::Path::new(directory).join("master.wav").to_string_lossy().into_owned(),
                "tracks": summary.tracks,
                "manifest_bytes": summary.manifest_bytes,
                "cue_bytes": summary.cue_bytes,
                "sectors": summary.image_sectors,
                "bytes": summary.image_bytes,
                "master_bytes": summary.master_bytes,
            })
            .to_string(),
            Err(code) => serde_json::json!({"ok": false, "code": code}).to_string(),
        }
    }
}
