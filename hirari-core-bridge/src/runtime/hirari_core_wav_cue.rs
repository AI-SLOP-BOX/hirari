impl HirariCore {
    /// Embeds the project's ranged markers as RIFF WAVE `cue ` points with
    /// matching `LIST adtl` labels into an existing WAV file, replacing any
    /// previous cue/adtl chunks while preserving all other chunks.
    pub fn embed_wav_cue_markers_json(&self, path: &str) -> String {
        if path.trim().is_empty() || path.contains('\0') {
            return serde_json::json!({"ok": false, "code": "invalid_path"}).to_string();
        }
        let ranges = self.cycle_marker_export_ranges();
        let mut markers: Vec<(u32, String, u32)> = Vec::new();
        for range in ranges.iter().filter(|range| range.end_sample > range.start_sample) {
            let Ok(offset) = u32::try_from(range.start_sample) else {
                return serde_json::json!({"ok": false, "code": "invalid_marker_position"})
                    .to_string();
            };
            markers.push((markers.len() as u32 + 1, range.name.clone(), offset));
        }
        if markers.is_empty() {
            return serde_json::json!({"ok": false, "code": "no_ranged_markers"}).to_string();
        }
        if markers.len() > 999 {
            return serde_json::json!({"ok": false, "code": "invalid_cue_markers"}).to_string();
        }
        match crate::delivery::embed_wav_cue_markers(std::path::Path::new(path), &markers) {
            Ok(bytes) => serde_json::json!({
                "ok": true,
                "operation": "embed_wav_cue_markers",
                "path": path,
                "markers": markers.len(),
                "bytes": bytes,
            })
            .to_string(),
            Err(code) => serde_json::json!({"ok": false, "code": code}).to_string(),
        }
    }

    /// Reads RIFF WAVE `cue ` points and their `LIST adtl` labels back as
    /// `{id, label, sample_offset}` entries.
    pub fn wav_cue_markers_json(&self, path: &str) -> String {
        if path.trim().is_empty() || path.contains('\0') {
            return serde_json::json!({"ok": false, "code": "invalid_path"}).to_string();
        }
        match crate::delivery::read_wav_cue_markers(std::path::Path::new(path)) {
            Ok(markers) => {
                let entries: Vec<serde_json::Value> = markers
                    .iter()
                    .map(|marker| {
                        serde_json::json!({
                            "id": marker.id,
                            "label": marker.label,
                            "sample_offset": marker.sample_offset,
                        })
                    })
                    .collect();
                serde_json::json!({
                    "ok": true,
                    "operation": "wav_cue_markers",
                    "markers": entries,
                })
                .to_string()
            }
            Err(code) => serde_json::json!({"ok": false, "code": code}).to_string(),
        }
    }
}
