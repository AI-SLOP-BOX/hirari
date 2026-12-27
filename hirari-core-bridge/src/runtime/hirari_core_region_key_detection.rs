/// Detects the key of a region's decoded audio via chroma energy and,
/// when `apply` is true, applies it to both the Core tonal copy and the
/// native engine scale. Long regions are analyzed over their first
/// twelve seconds.
impl HirariCore {
    pub fn detect_region_key_json(&self, tid: u32, rid: u32, apply: bool) -> String {
        if tid == 0 || rid == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_key_detection_request"})
                .to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let channels = engine.get_region_channel_count(tid, rid);
        let sample_rate = engine.get_region_sample_rate(tid, rid);
        let sample_count = engine.get_region_source_frame_count(tid, rid);
        if !(1..=32).contains(&channels)
            || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
            || sample_count < 1024
        {
            return serde_json::json!({"ok": false, "code": "key_source_unavailable"}).to_string();
        }
        let frames = sample_count.min((12.0 * sample_rate) as u64);
        let audio =
            engine.get_region_audio_interleaved_range(tid, rid, 0, frames as u32, channels);
        if audio.len() != frames as usize * channels as usize {
            return serde_json::json!({"ok": false, "code": "key_audio_read_failed"}).to_string();
        }
        let mut mono = Vec::with_capacity(frames as usize);
        for frame in 0..frames as usize {
            let base = frame * channels as usize;
            let mut sum = 0.0f32;
            for channel in 0..channels as usize {
                sum += audio[base + channel];
            }
            mono.push(sum / channels as f32);
        }
        let Some(detection) = crate::audio_key_detection::detect_key_audio(&mono, sample_rate)
        else {
            return serde_json::json!({"ok": false, "code": "key_not_detected"}).to_string();
        };
        let mut applied = false;
        if apply {
            let previous_root = self.tonal_root();
            let previous_scale = self.tonal_scale_type();
            if !self.set_tonal_scale(detection.root, detection.scale_type)
                || !engine.set_project_scale(detection.root, detection.scale_type as i32)
            {
                self.set_tonal_scale(previous_root, previous_scale);
                return serde_json::json!({
                    "ok": false,
                    "code": "key_apply_failed",
                    "root": detection.root,
                    "scale_type": detection.scale_type,
                    "confidence": detection.confidence,
                })
                .to_string();
            }
            applied = true;
        }
        serde_json::json!({
            "ok": true,
            "operation": "detect_region_key",
            "track_id": tid,
            "region_id": rid,
            "root": detection.root,
            "scale_type": detection.scale_type,
            "scale": if detection.scale_type == 0 { "major" } else { "minor" },
            "confidence": detection.confidence,
            "applied": applied,
        })
        .to_string()
    }
}
