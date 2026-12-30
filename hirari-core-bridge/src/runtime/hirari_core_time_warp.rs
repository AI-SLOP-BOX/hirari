impl HirariCore {
    /// Time-warp editing: moves the given musical beat to `target_sample`
    /// by rewriting the tempo of the last tempo event strictly before that
    /// beat (as a step tempo in the engine's 20..300 BPM range). Earlier
    /// events and anything at or after the target beat are preserved.
    pub fn time_warp_beat_to_sample_json(&self, target_beat: f64, target_sample: u64) -> String {
        let fail = |code: &'static str, retryable: bool| {
            serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": retryable,
                "target_beat": target_beat,
                "target_sample": target_sample,
            })
            .to_string()
        };
        if !target_beat.is_finite() || target_beat <= 0.0 || target_sample == 0 {
            return fail("invalid_time_warp_target", false);
        }
        let Some(engine) = self.engine_opt() else {
            return fail("engine_unavailable", true);
        };
        let sample_rate = engine.get_sample_rate();
        if !sample_rate.is_finite() || !(8_000.0..=384_000.0).contains(&sample_rate) {
            return fail("invalid_sample_rate", false);
        }
        let flat = self.tempo_read_events();
        let events: Vec<(f64, f64, bool)> = flat
            .chunks_exact(3)
            .map(|chunk| (chunk[0], chunk[1], chunk[2] != 0.0))
            .collect();
        let Some((anchor_beat, old_bpm, old_ramp)) = events
            .iter()
            .rev()
            .find(|(beat, _, _)| *beat < target_beat - 1.0e-9)
            .copied()
        else {
            return fail("no_tempo_anchor", false);
        };
        let anchor_sample = self.beats_to_samples(anchor_beat);
        if target_sample <= anchor_sample {
            return fail("time_warp_target_before_anchor", false);
        }
        let seconds = (target_sample - anchor_sample) as f64 / sample_rate;
        let delta_beats = target_beat - anchor_beat;
        let bpm = 60.0 * delta_beats / seconds;
        if !bpm.is_finite() || !(20.0..=300.0).contains(&bpm) {
            return fail("time_warp_tempo_out_of_range", false);
        }
        if !self.set_tempo_event(anchor_beat, bpm, false) {
            return fail("time_warp_write_failed", true);
        }
        let mapped_sample = self.beats_to_samples(target_beat);
        let tolerance = 8u64.max(target_sample / 10_000);
        if mapped_sample.abs_diff(target_sample) > tolerance {
            let _ = self.set_tempo_event(anchor_beat, old_bpm, old_ramp);
            return fail("time_warp_verify_failed", false);
        }
        serde_json::json!({
            "ok": true,
            "target_beat": target_beat,
            "target_sample": target_sample,
            "anchor_beat": anchor_beat,
            "bpm": bpm,
            "mapped_sample": mapped_sample,
        })
        .to_string()
    }
}
