
impl HirariCore {
    /// Nudges one processing step's parameter by a fixed per-operation step
    /// (`direction` +1 or -1), clamping to the operation's supported range.
    /// Returns false without writing when the operation has no parameter,
    /// the step is missing, the direction is invalid, or the value is
    /// already at the boundary.
    pub fn adjust_region_processing_step_parameter(
        &self,
        tid: u32,
        rid: u32,
        step_id: u32,
        direction: i32,
    ) -> bool {
        if direction != -1 && direction != 1 {
            return false;
        }
        let Some(mut steps) = self.read_region_processing_steps(tid, rid) else {
            return false;
        };
        let Some(step) = steps.iter_mut().find(|(id, ..)| *id == step_id) else {
            return false;
        };
        let operation = step.1.clone();
        let name = operation.trim().to_ascii_lowercase();
        let (delta, minimum, maximum): (f32, f32, f32) = match name.as_str() {
            "gain" | "gain_db" | "region_gain" => (1.0, -48.0, 48.0),
            "normalize" | "normalize_peak" | "normalize_peak_to" => (0.5, -60.0, 0.0),
            "pitch_shift" | "pitchshift" | "pitch-shift" | "pitch"
            | "pitch_shift_formant" | "pitch_shift_preserve_formant"
            | "pitch_preserve_formant" | "formant_pitch_shift" | "formant_shift"
            | "formantshift" | "formant-shift" | "formant" => (1.0, -24.0, 24.0),
            "fade_in" | "fadein" | "fade-in" | "fade_out" | "fadeout" | "fade-out" => {
                (0.05, 0.0, 10.0)
            }
            "time_stretch" | "timestretch" | "time-stretch" | "stretch" => (0.05, 0.25, 4.0),
            "stereo_width" | "stereowidth" | "stereo-width" | "width" => (0.1, 0.0, 2.0),
            "normalize_loudness" | "normalize_lufs" | "loudness_normalize" | "lufs" => {
                (1.0, -40.0, 0.0)
            }
            "high_pass" | "highpass" | "hpf" | "low_pass" | "lowpass" | "lpf"
            | "band_pass" | "bandpass" | "bpf" | "notch" | "band_stop" | "bandstop" => {
                (100.0, 20.0, 20_000.0)
            }
            _ => return false,
        };
        let current = step.2;
        let next = ((current + delta * direction as f32).clamp(minimum, maximum) * 10_000.0)
            .round()
            / 10_000.0;
        if (next - current).abs() < 1.0e-6 {
            return false;
        }
        let Some(op) = RegionProcessOp::from_processing_step(&operation, next) else {
            return false;
        };
        if op.validate().is_err() {
            return false;
        }
        step.2 = next;
        self.write_region_processing_steps(tid, rid, &steps)
    }

    /// Removes one processing step from the chain.
    pub fn remove_region_processing_step(&self, tid: u32, rid: u32, step_id: u32) -> bool {
        let Some(mut steps) = self.read_region_processing_steps(tid, rid) else {
            return false;
        };
        let Some(index) = steps.iter().position(|(id, ..)| *id == step_id) else {
            return false;
        };
        steps.remove(index);
        self.write_region_processing_steps(tid, rid, &steps)
    }
}
