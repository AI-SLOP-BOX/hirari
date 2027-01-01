#[derive(Clone, Copy)]
enum RegionFilterMode {
    HighPass,
    LowPass,
    BandPass,
    Notch,
}

#[derive(Clone, Copy)]
enum RegionProcessOp {
    Normalize {
        target_dbfs: f64,
    },
    RemoveDc,
    Gain {
        db: f64,
    },
    Silence,
    Reverse,
    PitchShift {
        semitones: f64,
        preserve_formant: bool,
    },
    FormantShift {
        semitones: f64,
    },
    FadeIn {
        seconds: f64,
    },
    FadeOut {
        seconds: f64,
    },
    InvertPhase,
    SwapChannels,
    TimeStretch {
        ratio: f32,
    },
    MonoSum,
    StereoWidth {
        width: f32,
    },
    HighPass {
        cutoff_hz: f32,
    },
    LowPass {
        cutoff_hz: f32,
    },
    BandPass {
        cutoff_hz: f32,
    },
    Notch {
        cutoff_hz: f32,
    },
    NormalizeLoudness {
        target_lufs: f32,
    },
}

impl RegionProcessOp {
    /// Maps one persisted processing-history step (`operation` name and
    /// `parameter`) to its audio op; unknown names return `None`.
    fn from_processing_step(operation: &str, parameter: f32) -> Option<RegionProcessOp> {
        let name = operation.trim().to_ascii_lowercase();
        let op = match name.as_str() {
            "gain" | "gain_db" | "region_gain" => RegionProcessOp::Gain {
                db: f64::from(parameter),
            },
            "normalize" | "normalize_peak" | "normalize_peak_to" => RegionProcessOp::Normalize {
                target_dbfs: f64::from(parameter),
            },
            "remove_dc" | "dc" | "dc_offset" => RegionProcessOp::RemoveDc,
            "silence" => RegionProcessOp::Silence,
            "reverse" => RegionProcessOp::Reverse,
            "pitch_shift" | "pitchshift" | "pitch-shift" | "pitch" => RegionProcessOp::PitchShift {
                semitones: f64::from(parameter),
                preserve_formant: false,
            },
            "pitch_shift_formant"
            | "pitch_shift_preserve_formant"
            | "pitch_preserve_formant"
            | "formant_pitch_shift" => RegionProcessOp::PitchShift {
                semitones: f64::from(parameter),
                preserve_formant: true,
            },
            "formant_shift" | "formantshift" | "formant-shift" | "formant" => {
                RegionProcessOp::FormantShift {
                    semitones: f64::from(parameter),
                }
            }
            "fade_in" | "fadein" | "fade-in" => RegionProcessOp::FadeIn {
                seconds: f64::from(parameter),
            },
            "fade_out" | "fadeout" | "fade-out" => RegionProcessOp::FadeOut {
                seconds: f64::from(parameter),
            },
            "invert_phase" | "invert-phase" | "phase_invert" | "invert_polarity"
            | "polarity_invert" => RegionProcessOp::InvertPhase,
            "swap_channels" | "swap-channels" | "swap_lr" | "stereo_flip" => {
                RegionProcessOp::SwapChannels
            }
            "time_stretch" | "timestretch" | "time-stretch" | "stretch" => {
                RegionProcessOp::TimeStretch { ratio: parameter }
            }
            "mono" | "mono_sum" | "monosum" | "downmix_mono" => RegionProcessOp::MonoSum,
            "stereo_width" | "stereowidth" | "stereo-width" | "width" => {
                RegionProcessOp::StereoWidth { width: parameter }
            }
            "high_pass" | "highpass" | "hpf" => RegionProcessOp::HighPass {
                cutoff_hz: parameter,
            },
            "low_pass" | "lowpass" | "lpf" => RegionProcessOp::LowPass {
                cutoff_hz: parameter,
            },
            "band_pass" | "bandpass" | "bpf" => RegionProcessOp::BandPass {
                cutoff_hz: parameter,
            },
            "notch" | "band_stop" | "bandstop" => RegionProcessOp::Notch {
                cutoff_hz: parameter,
            },
            "normalize_loudness" | "normalize_lufs" | "loudness_normalize" | "lufs" => {
                RegionProcessOp::NormalizeLoudness {
                    target_lufs: parameter,
                }
            }
            _ => return None,
        };
        Some(op)
    }

    /// Param bounds, refused before any region access: gain must be
    /// finite with |dB| <= 48 (reject, not clamp — house style is to
    /// refuse absurd values with feedback); normalize targets must be
    /// finite and <= 0 dBFS.
    fn validate(&self) -> Result<(), &'static str> {
        match *self {
            RegionProcessOp::Gain { db } if !db.is_finite() || db.abs() > 48.0 => {
                Err("invalid_gain_db")
            }
            RegionProcessOp::Normalize { target_dbfs }
                if !target_dbfs.is_finite() || target_dbfs > 0.0 =>
            {
                Err("invalid_target_dbfs")
            }
            RegionProcessOp::PitchShift { semitones, .. }
                if !semitones.is_finite() || semitones.abs() > 24.0 =>
            {
                Err("invalid_pitch_semitones")
            }
            RegionProcessOp::FormantShift { semitones }
                if !semitones.is_finite() || semitones.abs() > 24.0 =>
            {
                Err("invalid_formant_semitones")
            }
            RegionProcessOp::FadeIn { seconds } | RegionProcessOp::FadeOut { seconds }
                if !seconds.is_finite() || !(0.0..=10.0).contains(&seconds) =>
            {
                Err("invalid_fade_seconds")
            }
            RegionProcessOp::TimeStretch { ratio }
                if !ratio.is_finite() || !(0.25..=4.0).contains(&ratio) =>
            {
                Err("invalid_time_stretch_ratio")
            }
            RegionProcessOp::StereoWidth { width }
                if !width.is_finite() || !(0.0..=2.0).contains(&width) =>
            {
                Err("invalid_stereo_width")
            }
            RegionProcessOp::NormalizeLoudness { target_lufs }
                if !target_lufs.is_finite() || !(-40.0..=0.0).contains(&target_lufs) =>
            {
                Err("invalid_lufs_target")
            }
            RegionProcessOp::HighPass { cutoff_hz }
            | RegionProcessOp::LowPass { cutoff_hz }
            | RegionProcessOp::BandPass { cutoff_hz }
            | RegionProcessOp::Notch { cutoff_hz }
                if !cutoff_hz.is_finite() || !(20.0..=20_000.0).contains(&cutoff_hz) =>
            {
                Err("invalid_filter_cutoff")
            }
            _ => Ok(()),
        }
    }

    fn file_name(&self) -> &'static str {
        match *self {
            RegionProcessOp::Normalize { target_dbfs } if target_dbfs == 0.0 => "normalize",
            RegionProcessOp::Normalize { .. } => "normalize-to",
            RegionProcessOp::RemoveDc => "remove-dc",
            RegionProcessOp::Gain { .. } => "gain",
            RegionProcessOp::Silence => "silence",
            RegionProcessOp::Reverse => "reverse",
            RegionProcessOp::PitchShift {
                preserve_formant: true,
                ..
            } => "pitch-shift-formant",
            RegionProcessOp::PitchShift { .. } => "pitch-shift",
            RegionProcessOp::FormantShift { .. } => "formant-shift",
            RegionProcessOp::FadeIn { .. } => "fade-in",
            RegionProcessOp::FadeOut { .. } => "fade-out",
            RegionProcessOp::InvertPhase => "invert-phase",
            RegionProcessOp::SwapChannels => "swap-channels",
            RegionProcessOp::TimeStretch { .. } => "time-stretch",
            RegionProcessOp::MonoSum => "mono-sum",
            RegionProcessOp::StereoWidth { .. } => "stereo-width",
            RegionProcessOp::NormalizeLoudness { .. } => "normalize-loudness",
            RegionProcessOp::HighPass { .. } => "high-pass",
            RegionProcessOp::LowPass { .. } => "low-pass",
            RegionProcessOp::BandPass { .. } => "band-pass",
            RegionProcessOp::Notch { .. } => "notch",
        }
    }

    fn undo_label(&self) -> &'static str {
        match *self {
            RegionProcessOp::Normalize { target_dbfs } if target_dbfs == 0.0 => {
                "Normalize Region Peak"
            }
            RegionProcessOp::Normalize { .. } => "Normalize Region Peak To",
            RegionProcessOp::RemoveDc => "Remove Region DC",
            RegionProcessOp::Gain { .. } => "Apply Region Gain",
            RegionProcessOp::Silence => "Silence Region",
            RegionProcessOp::Reverse => "Reverse Region",
            RegionProcessOp::PitchShift {
                preserve_formant: true,
                ..
            } => "Formant-Preserving Pitch Shift Region",
            RegionProcessOp::PitchShift { .. } => "Pitch Shift Region",
            RegionProcessOp::FormantShift { .. } => "Formant Shift Region",
            RegionProcessOp::FadeIn { .. } => "Fade In Region",
            RegionProcessOp::FadeOut { .. } => "Fade Out Region",
            RegionProcessOp::InvertPhase => "Invert Region Phase",
            RegionProcessOp::SwapChannels => "Swap Region Channels",
            RegionProcessOp::TimeStretch { .. } => "Time Stretch Region",
            RegionProcessOp::MonoSum => "Mono Sum Region",
            RegionProcessOp::StereoWidth { .. } => "Stereo Width Region",
            RegionProcessOp::NormalizeLoudness { .. } => "Normalize Region Loudness",
            RegionProcessOp::HighPass { .. } => "High-Pass Region",
            RegionProcessOp::LowPass { .. } => "Low-Pass Region",
            RegionProcessOp::BandPass { .. } => "Band-Pass Region",
            RegionProcessOp::Notch { .. } => "Notch Region",
        }
    }

    fn filter_params(&self) -> Option<(f64, RegionFilterMode)> {
        match *self {
            RegionProcessOp::HighPass { cutoff_hz } => {
                Some((f64::from(cutoff_hz), RegionFilterMode::HighPass))
            }
            RegionProcessOp::LowPass { cutoff_hz } => {
                Some((f64::from(cutoff_hz), RegionFilterMode::LowPass))
            }
            RegionProcessOp::BandPass { cutoff_hz } => {
                Some((f64::from(cutoff_hz), RegionFilterMode::BandPass))
            }
            RegionProcessOp::Notch { cutoff_hz } => {
                Some((f64::from(cutoff_hz), RegionFilterMode::Notch))
            }
            _ => None,
        }
    }
}
