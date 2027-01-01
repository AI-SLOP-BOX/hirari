impl HirariCore {
    /// Writes a DDP image manifest JSON sidecar from the project's ranged
    /// markers at 44.1 kHz. The manifest records CD sector timing for each
    /// track; it is metadata only, not a proprietary DDP audio image.
    pub fn export_ddp_manifest_json(
        &self,
        path: &str,
        album_title: &str,
        catalog_number: &str,
        performer: &str,
    ) -> String {
        if path.trim().is_empty() || path.contains('\0') {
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
        let Some(manifest) = crate::delivery::build_ddp_manifest(
            album_title,
            catalog_number,
            performer,
            &ranges,
            sample_rate,
        ) else {
            return serde_json::json!({"ok": false, "code": "invalid_ddp_manifest"}).to_string();
        };
        match crate::delivery::write_ddp_manifest(std::path::Path::new(path), &manifest) {
            Ok(bytes) => serde_json::json!({
                "ok": true,
                "operation": "export_ddp_manifest",
                "path": path,
                "tracks": manifest.tracks.len(),
                "total_sectors": manifest.total_sectors().unwrap_or(0),
                "bytes": bytes,
            })
            .to_string(),
            Err(code) => serde_json::json!({"ok": false, "code": code}).to_string(),
        }
    }
}
