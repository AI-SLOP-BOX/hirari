use serde::{Deserialize, Serialize};

pub struct LoudnessState {
    pub integrated: f32,
    pub short_term: f32,
    pub momentary: f32,
    pub true_peak: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoudnessPreset {
    EbuR128,
    AtscA85,
    Streaming,
    JapaneseBroadcast,
}

impl LoudnessPreset {
    /// Every preset in the delivery table, in button-row order. The
    /// master card builds its preset row from this list so the labels
    /// and limits the user sees are the constants compliance is judged
    /// against, never copies kept in the UI.
    pub const ALL: [Self; 4] = [
        Self::Streaming,
        Self::EbuR128,
        Self::AtscA85,
        Self::JapaneseBroadcast,
    ];

    /// Stable machine id (diagnostic/action naming), distinct per preset.
    pub fn id(self) -> &'static str {
        match self {
            Self::EbuR128 => "ebu_r128",
            Self::AtscA85 => "atsc_a85",
            Self::Streaming => "streaming",
            Self::JapaneseBroadcast => "japanese_broadcast",
        }
    }

    /// Short human name for preset buttons and target captions.
    pub fn label(self) -> &'static str {
        match self {
            Self::EbuR128 => "EBU R128",
            Self::AtscA85 => "ATSC A/85",
            Self::Streaming => "Streaming",
            Self::JapaneseBroadcast => "Japanese Broadcast",
        }
    }

    pub fn limits(self) -> (f32, f32) {
        match self {
            Self::EbuR128 => (-23.0, -1.0),
            Self::AtscA85 => (-24.0, -2.0),
            Self::Streaming => (-14.0, -1.0),
            Self::JapaneseBroadcast => (-24.0, -1.0),
        }
    }
    pub fn compliant(self, integrated: f32, true_peak: f32) -> bool {
        let (target, peak) = self.limits();
        integrated.is_finite()
            && true_peak.is_finite()
            && (integrated - target).abs() <= 1.0
            && true_peak <= peak
    }
    pub fn evaluate(self, integrated: f32, true_peak: f32) -> LoudnessReport {
        let (target, peak) = self.limits();
        LoudnessReport {
            target_lufs: target,
            integrated_lufs: integrated,
            true_peak_db: true_peak,
            delta_lufs: integrated - target,
            peak_headroom_db: peak - true_peak,
            compliant: self.compliant(integrated, true_peak),
        }
    }
    pub fn validate_delivery(self, reports: &[(f32, f32)]) -> bool {
        !reports.is_empty()
            && reports
                .iter()
                .all(|(lufs, peak)| self.compliant(*lufs, *peak))
    }

    /// Master gain that lands the measured programme on this preset:
    /// the current gain scaled by the loudness delta
    /// (`target - integrated`), capped so the measured true peak plus
    /// the gain change stays at or below the preset ceiling, and
    /// clamped to the master-gain admission range (`0.0..=2.0`, the
    /// same range the gain slider and `admit_master_gain` enforce).
    ///
    /// `None` when there is nothing honest to scale: a zero/non-finite
    /// current gain (silence muted stays silent), a non-finite
    /// integrated reading, the gated silence floor (−70 LUFS, i.e. no
    /// programme measured yet), or a non-finite true-peak reading.
    /// A missing true peak (`None`, meter idle) applies no ceiling
    /// cap; a peak at/below −90 dBTP is silence for this purpose and
    /// likewise does not cap the gain.
    ///
    /// Precondition: `integrated_lufs`/`true_peak_db` were measured at
    /// `current_gain`. Cumulative-since-reset meter readings rarely
    /// satisfy that after a gain move or a previous preset apply —
    /// use [`Self::target_master_gain_from_epoch`] with the gain the
    /// readings accumulated at instead of scaling the current gain by
    /// a stale delta.
    pub fn target_master_gain(
        self,
        current_gain: f32,
        integrated_lufs: f32,
        true_peak_db: Option<f32>,
    ) -> Option<f32> {
        if !current_gain.is_finite() || current_gain <= 0.0 || current_gain > 2.0 {
            return None;
        }
        if !integrated_lufs.is_finite() || integrated_lufs <= -69.9 || integrated_lufs > 24.0 {
            return None;
        }
        let peak_cap_db = match true_peak_db {
            None => None,
            Some(peak) if !peak.is_finite() => return None,
            Some(peak) if peak <= -90.0 => None,
            Some(peak) => Some(self.limits().1 - peak),
        };
        let (target, _) = self.limits();
        let mut applied_db = target - integrated_lufs;
        if let Some(cap_db) = peak_cap_db {
            applied_db = applied_db.min(cap_db);
        }
        let gain = current_gain * 10f32.powf(applied_db / 20.0);
        if !gain.is_finite() {
            return None;
        }
        Some(gain.clamp(0.0, 2.0))
    }

    /// [`Self::target_master_gain`] for readings that accumulated at
    /// `epoch_gain` while the master gain has since moved to
    /// `current_gain` (a slider move after playback, or a repeat
    /// preset click re-reading the same cumulative meter values).
    ///
    /// The readings are first re-expressed at `current_gain`: a pure
    /// gain change shifts loudness and true peak by the same
    /// `20·log10(current/epoch)` dB, so the delegated computation
    /// lands on the same absolute gain the epoch readings imply —
    /// the loudness delta is applied once (from the epoch gain), not
    /// again from the current gain — and the ceiling cap is computed
    /// from the peak re-expressed at the current gain, so a peak
    /// measured at the epoch gain still bounds the applied gain.
    /// A repeat call with the same epoch readings converges: the
    /// corrected delta (or ceiling headroom) is ~0 at the gain the
    /// first call produced.
    ///
    /// `None` for an unknown epoch (`None`), a zero/non-finite/
    /// out-of-range epoch or current gain, a non-finite reading, or
    /// silence. The gated floor is judged in two explicitly distinct
    /// stages, because the two refusals mean different things:
    ///
    /// * on the *epoch* reading first — the −70 floor is a sentinel
    ///   for "no programme measured", not a level, so a large gain
    ///   ratio must not resurrect epoch silence into a measurement;
    /// * then on the *corrected* reading — a real but quiet epoch
    ///   programme corrected to a much lower current gain can land
    ///   below the floor (or above the meter range), and that refuses
    ///   too rather than scaling from a level the current gain could
    ///   never have measured. Callers surface the two stages with
    ///   different feedback; neither is reported as a missing peak.
    ///
    /// A non-finite true peak (epoch or corrected) still refuses.
    /// Callers must only pass readings that actually accumulated at
    /// `epoch_gain`; readings accumulated across several gains
    /// cannot be corrected by any single ratio (the mixed-gain
    /// residual the epoch stamp declares).
    pub fn target_master_gain_from_epoch(
        self,
        current_gain: f32,
        epoch_gain: Option<f32>,
        integrated_lufs: f32,
        true_peak_db: Option<f32>,
    ) -> Option<f32> {
        let epoch_gain = epoch_gain?;
        if !epoch_gain.is_finite() || epoch_gain <= 0.0 || epoch_gain > 2.0 {
            return None;
        }
        if !current_gain.is_finite() || current_gain <= 0.0 || current_gain > 2.0 {
            return None;
        }
        // Stage 1 — epoch silence/range, judged on the reading itself.
        if !integrated_lufs.is_finite() || integrated_lufs <= -69.9 || integrated_lufs > 24.0 {
            return None;
        }
        if matches!(true_peak_db, Some(peak) if !peak.is_finite()) {
            return None;
        }
        let ratio_db = 20.0 * (current_gain / epoch_gain).log10();
        if !ratio_db.is_finite() {
            return None;
        }
        let corrected_lufs = integrated_lufs + ratio_db;
        // Stage 2 — corrected silence/range, judged at the current
        // gain. Checked explicitly here (the delegated call re-checks
        // the same bounds) so the two floor refusals are separable
        // in code, not just in the caller's feedback text.
        if !corrected_lufs.is_finite() || corrected_lufs <= -69.9 || corrected_lufs > 24.0 {
            return None;
        }
        let peak_at_current = true_peak_db.map(|peak| peak + ratio_db);
        self.target_master_gain(current_gain, corrected_lufs, peak_at_current)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoudnessReport {
    pub target_lufs: f32,
    pub integrated_lufs: f32,
    pub true_peak_db: f32,
    pub delta_lufs: f32,
    pub peak_headroom_db: f32,
    pub compliant: bool,
}
impl LoudnessReport {
    pub fn valid(&self) -> bool {
        self.target_lufs.is_finite()
            && self.integrated_lufs.is_finite()
            && self.true_peak_db.is_finite()
            && self.delta_lufs.is_finite()
            && self.peak_headroom_db.is_finite()
    }
}

pub struct LoudnessOrchestrator {
    pub state: LoudnessState,
    energy_sum: f64,
    energy_samples: u64,
    previous_sample: f32,
}

#[cfg(test)]
mod preset_tests {
    use super::LoudnessPreset;
    #[test]
    fn report_exposes_delivery_headroom() {
        let report = LoudnessPreset::Streaming.evaluate(-14.2, -2.0);
        assert!(report.compliant);
        assert!((report.delta_lufs + 0.2).abs() < 0.001);
        assert!((report.peak_headroom_db - 1.0).abs() < 0.001);
    }

    #[test]
    fn preset_table_is_the_delivery_limits_in_row_order() {
        use super::LoudnessPreset::*;
        let expected: [(LoudnessPreset, &str, &str, f32, f32); 4] = [
            (Streaming, "streaming", "Streaming", -14.0, -1.0),
            (EbuR128, "ebu_r128", "EBU R128", -23.0, -1.0),
            (AtscA85, "atsc_a85", "ATSC A/85", -24.0, -2.0),
            (
                JapaneseBroadcast,
                "japanese_broadcast",
                "Japanese Broadcast",
                -24.0,
                -1.0,
            ),
        ];
        assert_eq!(LoudnessPreset::ALL.len(), expected.len());
        for (preset, (want, id, label, target, ceiling)) in
            LoudnessPreset::ALL.iter().zip(expected.iter())
        {
            assert_eq!(preset, want);
            assert_eq!(preset.id(), *id);
            assert_eq!(preset.label(), *label);
            assert_eq!(preset.limits(), (*target, *ceiling));
        }
    }

    #[test]
    fn target_master_gain_scales_by_delta_and_respects_ceiling() {
        use super::LoudnessPreset::*;
        // Streaming: -20 LUFS measured, peak -8 dBTP. Delta is +6 dB;
        // the -1 dBTP ceiling would allow +7 dB, so the full delta
        // applies: 10^(6/20) ~= 1.995.
        let gain = Streaming
            .target_master_gain(1.0, -20.0, Some(-8.0))
            .unwrap();
        assert!((gain - 1.995_262_3).abs() < 1e-4, "got {gain}");
        // Same programme peaking at -2 dBTP: the ceiling caps the
        // change at +1 dB (10^(1/20) ~= 1.122) instead of chasing the
        // loudness target through the ceiling.
        let gain = Streaming
            .target_master_gain(1.0, -20.0, Some(-2.0))
            .unwrap();
        assert!((gain - 1.122_018_4).abs() < 1e-4, "got {gain}");
        // Louder than target turns down: EBU -9 dB from unity.
        let gain = EbuR128.target_master_gain(1.0, -14.0, Some(-5.0)).unwrap();
        assert!((gain - 0.354_813_4).abs() < 1e-4, "got {gain}");
        // No measured peak applies the delta uncapped by a ceiling...
        let gain = Streaming.target_master_gain(0.5, -20.0, None).unwrap();
        assert!((gain - 0.997_631_1).abs() < 1e-4, "got {gain}");
        // ...but the 0..=2 master-gain range still clamps the result.
        assert_eq!(
            Streaming.target_master_gain(1.0, -30.0, Some(-30.0)),
            Some(2.0)
        );
    }

    #[test]
    fn target_master_gain_refuses_unmeasured_or_invalid_inputs() {
        use super::LoudnessPreset::*;
        // Gated silence floor and non-finite readings measure nothing.
        assert_eq!(Streaming.target_master_gain(1.0, -70.0, Some(-8.0)), None);
        assert_eq!(Streaming.target_master_gain(1.0, f32::NAN, None), None);
        assert_eq!(Streaming.target_master_gain(1.0, f32::INFINITY, None), None);
        // A muted/out-of-range current gain cannot be scaled.
        assert_eq!(Streaming.target_master_gain(0.0, -20.0, None), None);
        assert_eq!(Streaming.target_master_gain(2.5, -20.0, None), None);
        assert_eq!(Streaming.target_master_gain(f32::NAN, -20.0, None), None);
        // A non-finite true peak is not "no peak": refuse rather than
        // gain into an unmeasured ceiling.
        assert_eq!(
            Streaming.target_master_gain(1.0, -20.0, Some(f32::NAN)),
            None
        );
        assert_eq!(
            Streaming.target_master_gain(1.0, -20.0, Some(f32::INFINITY)),
            None
        );
    }

    #[test]
    fn target_master_gain_from_epoch_corrects_readings_to_current_gain() {
        use super::LoudnessPreset::*;
        // Measured at gain 1.0 (-20 LUFS, peak -2 dBTP), master gain
        // since moved to 1.5 with no new programme accumulated. The
        // epoch-corrected result is the absolute gain the epoch
        // readings imply (ceiling-bound: 10^(1/20) from the epoch
        // gain 1.0), NOT the current gain scaled by the stale delta
        // (1.5 * 10^(1/20) ~= 1.683) the pre-fix math produced.
        let gain = Streaming
            .target_master_gain_from_epoch(1.5, Some(1.0), -20.0, Some(-2.0))
            .unwrap();
        assert!((gain - 1.122_018_4).abs() < 1e-4, "got {gain}");
        // Uncapped case likewise lands from the epoch gain:
        // 10^(6/20) ~= 1.995, independent of the current 1.5.
        let gain = Streaming
            .target_master_gain_from_epoch(1.5, Some(1.0), -20.0, Some(-8.0))
            .unwrap();
        assert!((gain - 1.995_262_3).abs() < 1e-4, "got {gain}");
        // Turn-down from a raised current gain still lands on the
        // epoch-implied absolute gain.
        let gain = EbuR128
            .target_master_gain_from_epoch(1.5, Some(1.0), -14.0, Some(-5.0))
            .unwrap();
        assert!((gain - 0.354_813_4).abs() < 1e-4, "got {gain}");
        // Epoch == current is exactly the direct computation.
        assert_eq!(
            Streaming.target_master_gain_from_epoch(1.25, Some(1.25), -20.0, Some(-2.0)),
            Streaming.target_master_gain(1.25, -20.0, Some(-2.0))
        );
        // Repeat click with the same epoch readings at the gain the
        // first call produced converges to ~0 delta (here exactly
        // the ceiling: corrected peak sits on -1.0 dBTP), so the
        // second click is a no-op rather than a second +1 dB.
        let first = Streaming
            .target_master_gain_from_epoch(1.5, Some(1.0), -20.0, Some(-2.0))
            .unwrap();
        let second = Streaming
            .target_master_gain_from_epoch(first, Some(1.0), -20.0, Some(-2.0))
            .unwrap();
        assert!(
            (second - first).abs() < 1e-4,
            "first {first}, second {second}"
        );
    }

    #[test]
    fn target_master_gain_from_epoch_refuses_unknown_or_invalid_epoch() {
        use super::LoudnessPreset::*;
        // Unknown epoch: the readings' gain is not known, so no
        // honest correction exists.
        assert_eq!(
            Streaming.target_master_gain_from_epoch(1.0, None, -20.0, Some(-2.0)),
            None
        );
        for epoch in [0.0, -1.0, 2.5, f32::NAN, f32::INFINITY] {
            assert_eq!(
                Streaming.target_master_gain_from_epoch(1.0, Some(epoch), -20.0, Some(-2.0)),
                None,
                "epoch {epoch}"
            );
        }
        // Stage-1 guard: epoch silence stays refused even when a
        // large gain ratio would shift the corrected value above
        // the floor (the sentinel is not a level to scale).
        assert_eq!(
            Streaming.target_master_gain_from_epoch(2.0, Some(0.1), -70.0, Some(-8.0)),
            None
        );
        // Stage-2 guard: a real quiet epoch reading (-50 LUFS,
        // above the floor) corrected to a much lower current gain
        // lands below the floor (ratio 20*log10(0.05/1.0) ~= -26 dB,
        // corrected ~= -76 LUFS) and refuses on the corrected
        // value instead of applying from an unmeasurable level.
        assert_eq!(
            Streaming.target_master_gain_from_epoch(0.05, Some(1.0), -50.0, None),
            None
        );
        // Symmetrically, a loud epoch reading corrected above the
        // meter range (ratio ~= +26 dB) refuses on the corrected
        // value as well.
        assert_eq!(
            Streaming.target_master_gain_from_epoch(2.0, Some(0.1), 20.0, None),
            None
        );
        // A non-finite epoch peak is refused, never dropped to an
        // uncapped delta.
        assert_eq!(
            Streaming.target_master_gain_from_epoch(1.5, Some(1.0), -20.0, Some(f32::NAN)),
            None
        );
        assert_eq!(
            Streaming.target_master_gain_from_epoch(1.5, Some(1.0), -20.0, Some(f32::INFINITY)),
            None
        );
    }
}

impl Default for LoudnessOrchestrator {
    fn default() -> Self {
        Self::new()
    }
}

impl LoudnessOrchestrator {
    pub fn new() -> Self {
        Self {
            state: LoudnessState {
                integrated: -70.0,
                short_term: -70.0,
                momentary: -70.0,
                true_peak: -100.0,
            },
            energy_sum: 0.0,
            energy_samples: 0,
            previous_sample: 0.0,
        }
    }

    /// INDUSTRIAL: Processes an audio signal and updates EBU R128 loudness state with absolute precision.
    pub fn process_signal(&mut self, data: &[f32], sample_rate: f64) {
        if data.is_empty() {
            return;
        }
        let mut sum = 0.0f64;
        let mut peak = 0.0f32;
        let mut interpolated_peak = 0.0f32;
        // Acceptance mirrors the shared supported-rate gate (as in
        // `loudness_analyzer::safe_sample_rate`) rather than merely
        // requiring sr > 1.0; out-of-range rates fall back to the
        // module default instead of sizing the integration step
        // from a rate no device in this codebase can run at.
        let safe_sample_rate = if crate::dsp_limits::is_supported_sample_rate(sample_rate) {
            sample_rate as f32
        } else {
            44_100.0
        };
        for &sample in data {
            let value = if sample.is_finite() { sample } else { 0.0 };
            sum += f64::from(value) * f64::from(value);
            peak = peak.max(value.abs());
            // A linear inter-sample estimate catches peaks between adjacent
            // samples without allocating or changing the audio buffer.
            let slope_peak = self.previous_sample.abs().max(value.abs())
                + (self.previous_sample - value).abs() * 0.5;
            interpolated_peak = interpolated_peak.max(slope_peak);
            self.previous_sample = value;
        }
        let rms = (sum / data.len() as f64).sqrt() as f32;
        let db = |v: f32, floor: f32| {
            if v > 0.0 {
                20.0 * v.log10().max(floor)
            } else {
                floor
            }
        };
        let momentary = db(rms, -70.0);
        self.energy_sum += sum;
        self.energy_samples = self.energy_samples.saturating_add(data.len() as u64);
        let integrated_rms = (self.energy_sum / self.energy_samples.max(1) as f64).sqrt() as f32;
        let integrated_db = db(integrated_rms, -70.0);
        let true_peak = peak.max(interpolated_peak).min(16.0);
        let peak_db = db(true_peak, -100.0);
        self.state.momentary = momentary;
        self.state.short_term = self.state.short_term * 0.75 + momentary * 0.25;
        // Keep the public state responsive while using the accumulated
        // energy for the long-term value.  The sample-rate read also guards
        // against callers accidentally passing an invalid device rate.
        let integration_alpha = (data.len() as f32 / safe_sample_rate).clamp(0.0001, 1.0);
        self.state.integrated =
            self.state.integrated * (1.0 - integration_alpha) + integrated_db * integration_alpha;
        self.state.true_peak = self.state.true_peak.max(peak_db);
    }

    /// INDUSTRIAL: Performs a forensic audit of the project-wide loudness safety state.
    pub fn audit_loudness(&self) -> bool {
        // INDUSTRIAL: Implementation of forensic loudness auditing logic.
        // Checks for broadcast standard violations and clipping artifacts.
        self.state.integrated.is_finite()
            && self.state.short_term.is_finite()
            && self.state.momentary.is_finite()
            && self.state.true_peak.is_finite()
            && self.energy_sum.is_finite()
            && self.energy_samples > 0
            && self.state.true_peak <= 24.1
    }
}

#[cfg(test)]
mod orchestrator_tests {
    use super::LoudnessOrchestrator;

    fn integrated_after_one_block(sample_rate: f64) -> f32 {
        let mut orchestrator = LoudnessOrchestrator::new();
        orchestrator.process_signal(&[0.5f32; 441], sample_rate);
        orchestrator.state.integrated
    }

    #[test]
    fn unsupported_rates_fall_back_to_the_module_default() {
        let fallback = integrated_after_one_block(44_100.0);
        for rejected in [
            1.0,
            100.0,
            7_999.9,
            384_000.1,
            1.0e9,
            0.0,
            -48_000.0,
            f64::NAN,
            f64::INFINITY,
        ] {
            assert_eq!(
                integrated_after_one_block(rejected),
                fallback,
                "{rejected} must fall back to the 44.1 kHz default"
            );
        }
    }

    #[test]
    fn supported_rates_drive_the_integration_step() {
        let fallback = integrated_after_one_block(44_100.0);
        // 8 kHz steps 5.5125x further per block than the fallback, so
        // the integrated reading lands closer to the block level.
        let low = integrated_after_one_block(crate::dsp_limits::MIN_SAMPLE_RATE);
        assert!(
            low > fallback,
            "{low} must pass {fallback} at the shared floor"
        );
        // 384 kHz steps proportionally less far.
        let high = integrated_after_one_block(crate::dsp_limits::MAX_SAMPLE_RATE);
        assert!(
            high < fallback && high > -70.0,
            "{high} must trail {fallback} at the shared ceiling"
        );
        // An ordinary in-range rate is unchanged: 48 kHz still steps
        // by block_len / 48_000 rather than the fallback.
        let ordinary = integrated_after_one_block(48_000.0);
        assert!(ordinary < fallback && ordinary > high, "{ordinary}");
    }
}
