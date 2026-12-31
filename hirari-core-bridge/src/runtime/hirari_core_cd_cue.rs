impl HirariCore {
    /// Writes a Red Book style CUE sheet for the project's ranged markers
    /// referencing one continuous audio file. Returns stable error codes
    /// for invalid paths/filenames, missing ranges, invalid frames or I/O.
    pub fn export_cd_cue_sheet_json(&self, path: &str, audio_filename: &str) -> String {
        if path.trim().is_empty() || path.contains('\0') {
            return serde_json::json!({"ok": false, "code": "invalid_path"}).to_string();
        }
        if audio_filename.trim().is_empty()
            || audio_filename.len() > 256
            || audio_filename.contains('\0')
            || audio_filename.contains('\n')
            || audio_filename.contains('\r')
            || audio_filename.contains('"')
        {
            return serde_json::json!({"ok": false, "code": "invalid_audio_filename"})
                .to_string();
        }
        let ranges = self.cycle_marker_export_ranges();
        if ranges.is_empty() {
            return serde_json::json!({"ok": false, "code": "no_ranged_markers"}).to_string();
        }
        let sample_rate = self.get_sample_rate().round().max(1.0) as u32;
        match crate::delivery::write_cd_cue_sheet(
            std::path::Path::new(path),
            audio_filename,
            &ranges,
            sample_rate,
        ) {
            Ok(bytes) => serde_json::json!({
                "ok": true,
                "operation": "export_cd_cue_sheet",
                "path": path,
                "audio": audio_filename,
                "tracks": ranges
                    .iter()
                    .filter(|range| range.end_sample > range.start_sample)
                    .count()
                    .min(99),
                "bytes": bytes,
            })
            .to_string(),
            Err(code) => serde_json::json!({"ok": false, "code": code}).to_string(),
        }
    }
}
