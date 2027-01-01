impl HirariCore {
    /// Writes a raw CD PCM image (2352-byte sectors) from a 44.1 kHz stereo
    /// 16-bit PCM WAV file. The image is zero-padded to a whole sector.
    pub fn export_cd_raw_image_json(&self, wav_path: &str, image_path: &str) -> String {
        if wav_path.trim().is_empty()
            || image_path.trim().is_empty()
            || wav_path.contains('\0')
            || image_path.contains('\0')
        {
            return serde_json::json!({"ok": false, "code": "invalid_path"}).to_string();
        }
        match crate::delivery::write_cd_raw_image_from_wav(
            std::path::Path::new(wav_path),
            std::path::Path::new(image_path),
        ) {
            Ok((sectors, bytes)) => serde_json::json!({
                "ok": true,
                "operation": "export_cd_raw_image",
                "wav": wav_path,
                "image": image_path,
                "sectors": sectors,
                "bytes": bytes,
            })
            .to_string(),
            Err(code) => serde_json::json!({"ok": false, "code": code}).to_string(),
        }
    }
}
