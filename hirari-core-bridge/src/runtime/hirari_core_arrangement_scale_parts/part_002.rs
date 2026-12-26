impl HirariCore {


    /// Adds a video clip region to a Video track without decoding it
    /// as audio: geometry comes from the caller's duration, the
    /// region carries no audio buffer, and preview sync maps later
    /// playhead positions into clip-local time.
    pub fn add_video_region_json(
        &self,
        tid: u32,
        path: &str,
        start_seconds: f64,
        duration_seconds: f64,
    ) -> String {
        if tid == 0
            || path.is_empty()
            || path.contains('\0')
            || !start_seconds.is_finite()
            || start_seconds < 0.0
            || !duration_seconds.is_finite()
            || duration_seconds <= 0.0
        {
            return serde_json::json!({"ok": false, "code": "invalid_video_request"}).to_string();
        }
        if !std::path::Path::new(path).is_file() {
            return serde_json::json!({"ok": false, "code": "video_source_not_found"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).unwrap_or_default();
        let track = layout.as_array().and_then(|tracks| {
            tracks.iter().find(|track| {
                track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid))
            })
        });
        let Some(track) = track else {
            return serde_json::json!({"ok": false, "code": "track_not_found"}).to_string();
        };
        if track.get("type").and_then(serde_json::Value::as_str) != Some("Video") {
            return serde_json::json!({"ok": false, "code": "not_video_track"}).to_string();
        }
        let rate = self.get_sample_rate();
        if !rate.is_finite() || rate <= 0.0 {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        }
        let start_sample = (start_seconds * rate) as u64;
        let timeline_length = (duration_seconds * rate).ceil() as u64;
        if timeline_length == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_video_request"}).to_string();
        }
        let host = crate::audio_engine_delegate_ext::host(engine);
        let region_id = crate::region_jobs::add_video_region(
            host,
            tid,
            path.as_bytes(),
            start_sample,
            rate,
            timeline_length,
            timeline_length,
        );
        let Some(region_id) = region_id else {
            return serde_json::json!({"ok": false, "code": "video_region_add_rejected"})
                .to_string();
        };
        serde_json::json!({
            "ok": true,
            "operation": "add_video_region",
            "track_id": tid,
            "region_id": region_id,
            "path": path,
            "start_seconds": start_seconds,
            "duration_seconds": duration_seconds,
        })
        .to_string()
    }

    pub fn get_song_structure_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return String::new();
        };
        crate::engine_analysis_reads::song_structure_json(engine, crate::get_unified_engine(engine))
    }

    pub fn get_ai_advice(&self) -> Vec<String> {
        let mut results = Vec::new();
        let Some(engine) = self.engine_opt() else {
            return results;
        };
        let meter =
            crate::engine_analysis_reads::master_meter_data(crate::get_unified_engine(engine));
        results.push(crate::analysis_creative_advice(
            meter.true_peak_l,
            meter.true_peak_r,
            meter.correlation,
        ));
        results.push(crate::analysis_arrangement_advice(0));
        results
    }

    // --- COMPATIBILITY PASS-THROUGHS FOR UI ---
    pub fn get_mixer_levels_v(&self) -> Vec<f32> {
        let Some(engine) = self.engine_opt() else {
            return Vec::new();
        };
        let core = crate::get_unified_engine(engine);
        let l = crate::engine_analysis_reads::track_peaks_l(core);
        let r = crate::engine_analysis_reads::track_peaks_r(core);
        let count = l.len().min(r.len());
        let mut result = Vec::with_capacity(count * 2);
        for i in 0..count {
            result.push(l[i]);
            result.push(r[i]);
        }
        result
    }
    pub fn get_spectral_data_v(&self) -> Vec<f32> {
        let Some(engine) = self.engine_opt() else {
            return Vec::new();
        };
        let spectrum = crate::engine_analysis_reads::spectrum(crate::get_unified_engine(engine));
        crate::analysis_spectral_display(&spectrum, engine.get_sample_rate())
            .into_iter()
            .collect()
    }
    pub fn get_master_loudness(&self) -> LoudnessData {
        let Some(engine) = self.engine_opt() else {
            return LoudnessData::default();
        };
        let v = crate::engine_analysis_reads::master_meter_data(crate::get_unified_engine(engine));
        LoudnessData {
            integrated: v.integrated,
            short_term: v.short_term,
            true_peak_l: v.true_peak_l,
            true_peak_r: v.true_peak_r,
            correlation: v.correlation,
        }
    }
    pub fn get_intelligence_dashboard_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return String::new();
        };
        crate::engine_analysis_reads::intelligence_dashboard_json(crate::get_unified_engine(engine))
    }
    pub fn get_clashing_frequencies(&self) -> Vec<ClashData> {
        let Some(engine) = self.engine_opt() else {
            return Vec::new();
        };
        let meter =
            crate::engine_analysis_reads::master_meter_data(crate::get_unified_engine(engine));
        let encoded = crate::analysis_spectral_clashes(
            meter.true_peak_l,
            meter.true_peak_r,
            meter.correlation,
        );
        let mut result = Vec::new();
        for chunk in encoded.chunks(2) {
            if chunk.len() == 2 {
                result.push(ClashData {
                    frequency: chunk[0],
                    severity: chunk[1],
                });
            }
        }
        result
    }

}
