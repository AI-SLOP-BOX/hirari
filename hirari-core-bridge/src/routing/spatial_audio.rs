//! Spatial panning and binaural HRTF synthesis.
//!
//! Track spatial coordinates are the Cubase-style cube values in
//! -100..=100 (x right, y front, z up). Positions become an azimuth
//! (0 = front, +90 = right) and elevation (-90..=90), speaker gains for
//! the supported multichannel layouts, and a fixed 128-tap binaural HRTF
//! pair (interaural time difference from the Woodworth/Duda-Martin head
//! model, interaural level difference from head shadow, and an
//! elevation-dependent pinna reflection) for the holographic panner.

pub const SPATIAL_COORDINATE_LIMIT: f32 = 100.0;
pub const MAX_SPATIAL_HRTF_TAPS: usize = 128;
const HEAD_RADIUS_METERS: f32 = 0.0875;
const SPEED_OF_SOUND_METERS_PER_SECOND: f32 = 343.0;
const HRTF_CENTER_TAP: f32 = 64.0;
const HRTF_MAX_ITD_SAMPLES: f32 = 40.0;
const HRTF_SINC_RADIUS: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpatialLayout {
    Stereo,
    Quad,
    FiveDotOne,
    SevenDotOne,
    SevenDotOneDotFour,
}

impl SpatialLayout {
    pub fn parse(name: &str) -> Option<Self> {
        let layout = match name.trim().to_ascii_lowercase().as_str() {
            "stereo" | "2.0" => SpatialLayout::Stereo,
            "quad" | "4.0" => SpatialLayout::Quad,
            "5.1" | "five_dot_one" => SpatialLayout::FiveDotOne,
            "7.1" | "seven_dot_one" => SpatialLayout::SevenDotOne,
            "7.1.4" | "seven_dot_one_dot_four" | "atmos" => SpatialLayout::SevenDotOneDotFour,
            _ => return None,
        };
        Some(layout)
    }

    pub fn name(&self) -> &'static str {
        match self {
            SpatialLayout::Stereo => "stereo",
            SpatialLayout::Quad => "quad",
            SpatialLayout::FiveDotOne => "5.1",
            SpatialLayout::SevenDotOne => "7.1",
            SpatialLayout::SevenDotOneDotFour => "7.1.4",
        }
    }

    /// The next layout in the card's cycle (stereo -> quad -> 5.1 -> 7.1 -> 7.1.4).
    pub fn next(&self) -> Self {
        match self {
            SpatialLayout::Stereo => SpatialLayout::Quad,
            SpatialLayout::Quad => SpatialLayout::FiveDotOne,
            SpatialLayout::FiveDotOne => SpatialLayout::SevenDotOne,
            SpatialLayout::SevenDotOne => SpatialLayout::SevenDotOneDotFour,
            SpatialLayout::SevenDotOneDotFour => SpatialLayout::Stereo,
        }
    }
}

#[derive(Clone, Copy)]
struct SpeakerSpec {
    name: &'static str,
    azimuth: f32,
    elevation: f32,
    lfe: bool,
}

const fn speaker(name: &'static str, azimuth: f32, elevation: f32) -> SpeakerSpec {
    SpeakerSpec {
        name,
        azimuth,
        elevation,
        lfe: false,
    }
}

const fn lfe() -> SpeakerSpec {
    SpeakerSpec {
        name: "LFE",
        azimuth: 0.0,
        elevation: 0.0,
        lfe: true,
    }
}

fn layout_speakers(layout: SpatialLayout) -> Vec<SpeakerSpec> {
    match layout {
        SpatialLayout::Stereo => vec![speaker("L", -90.0, 0.0), speaker("R", 90.0, 0.0)],
        SpatialLayout::Quad => vec![
            speaker("L", -45.0, 0.0),
            speaker("R", 45.0, 0.0),
            speaker("Ls", -135.0, 0.0),
            speaker("Rs", 135.0, 0.0),
        ],
        SpatialLayout::FiveDotOne => vec![
            speaker("L", -30.0, 0.0),
            speaker("R", 30.0, 0.0),
            speaker("C", 0.0, 0.0),
            lfe(),
            speaker("Ls", -110.0, 0.0),
            speaker("Rs", 110.0, 0.0),
        ],
        SpatialLayout::SevenDotOne => vec![
            speaker("L", -30.0, 0.0),
            speaker("R", 30.0, 0.0),
            speaker("C", 0.0, 0.0),
            lfe(),
            speaker("Ls", -90.0, 0.0),
            speaker("Rs", 90.0, 0.0),
            speaker("Lrs", -150.0, 0.0),
            speaker("Rrs", 150.0, 0.0),
        ],
        SpatialLayout::SevenDotOneDotFour => vec![
            speaker("L", -30.0, 0.0),
            speaker("R", 30.0, 0.0),
            speaker("C", 0.0, 0.0),
            lfe(),
            speaker("Ls", -90.0, 0.0),
            speaker("Rs", 90.0, 0.0),
            speaker("Lrs", -150.0, 0.0),
            speaker("Rrs", 150.0, 0.0),
            speaker("Ltf", -45.0, 45.0),
            speaker("Rtf", 45.0, 45.0),
            speaker("Ltr", -135.0, 45.0),
            speaker("Rtr", 135.0, 45.0),
        ],
    }
}

fn direction(azimuth_deg: f32, elevation_deg: f32) -> [f32; 3] {
    let azimuth = azimuth_deg.to_radians();
    let elevation = elevation_deg.to_radians();
    let horizontal = elevation.cos();
    [
        azimuth.sin() * horizontal,
        azimuth.cos() * horizontal,
        elevation.sin(),
    ]
}

/// Converts spatial cube coordinates to `(azimuth_deg, elevation_deg)`;
/// non-finite coordinates are rejected, in-range values are clamped to
/// -100..=100.
pub fn spatial_angles(x: f32, y: f32, z: f32) -> Option<(f32, f32)> {
    if ![x, y, z].iter().all(|value| value.is_finite()) {
        return None;
    }
    let x = x.clamp(-SPATIAL_COORDINATE_LIMIT, SPATIAL_COORDINATE_LIMIT);
    let y = y.clamp(-SPATIAL_COORDINATE_LIMIT, SPATIAL_COORDINATE_LIMIT);
    let z = z.clamp(-SPATIAL_COORDINATE_LIMIT, SPATIAL_COORDINATE_LIMIT);
    let horizontal = (x * x + y * y).sqrt();
    if horizontal < 1.0e-6 && z.abs() < 1.0e-6 {
        return Some((0.0, 0.0));
    }
    let azimuth = x.atan2(y).to_degrees();
    let elevation = z.atan2(horizontal).to_degrees().clamp(-90.0, 90.0);
    Some((azimuth, elevation))
}

/// Calculates energy-normalized speaker gains for the layout at the
/// spatial position, returning `(gains, azimuth_deg, elevation_deg)`.
/// Stereo uses a constant-power balance on x; multichannel layouts use
/// dot-product energy panning over the speaker directions with LFE
/// silent, so front/back and height (7.1.4 overhead) positions route to
/// the matching speakers.
pub fn speaker_gains(
    layout: SpatialLayout,
    x: f32,
    y: f32,
    z: f32,
) -> Option<(Vec<(&'static str, f32)>, f32, f32)> {
    let (azimuth, elevation) = spatial_angles(x, y, z)?;
    if layout == SpatialLayout::Stereo {
        let pan = (x.clamp(-SPATIAL_COORDINATE_LIMIT, SPATIAL_COORDINATE_LIMIT)
            / SPATIAL_COORDINATE_LIMIT)
            .clamp(-1.0, 1.0);
        let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
        return Some((
            vec![("L", angle.cos()), ("R", angle.sin())],
            azimuth,
            elevation,
        ));
    }
    let source = direction(azimuth, elevation);
    let specs = layout_speakers(layout);
    let mut gains = Vec::with_capacity(specs.len());
    let mut energy = 0.0f32;
    for spec in &specs {
        let gain = if spec.lfe {
            0.0
        } else {
            let unit = direction(spec.azimuth, spec.elevation);
            let dot = (source[0] * unit[0] + source[1] * unit[1] + source[2] * unit[2]).max(0.0);
            dot.powi(8)
        };
        energy += gain * gain;
        gains.push((spec.name, gain));
    }
    if energy <= 1.0e-12 {
        // Fallback for a position between coarse speaker directions:
        // the nearest non-LFE speaker takes the energy.
        let mut best = 0usize;
        let mut best_dot = f32::NEG_INFINITY;
        for (index, spec) in specs.iter().enumerate() {
            if spec.lfe {
                continue;
            }
            let unit = direction(spec.azimuth, spec.elevation);
            let dot = source[0] * unit[0] + source[1] * unit[1] + source[2] * unit[2];
            if dot > best_dot {
                best_dot = dot;
                best = index;
            }
        }
        for (index, gain) in gains.iter_mut().enumerate() {
            gain.1 = if index == best { 1.0 } else { 0.0 };
        }
    } else {
        let scale = 1.0 / energy.sqrt();
        for gain in &mut gains {
            gain.1 *= scale;
        }
    }
    Some((gains, azimuth, elevation))
}

fn add_fractional_delay(taps: &mut [f32], delay: f32, gain: f32) {
    if !delay.is_finite() || !gain.is_finite() || gain == 0.0 {
        return;
    }
    for (index, out) in taps.iter_mut().enumerate() {
        let offset = index as f32 - delay;
        if offset.abs() > HRTF_SINC_RADIUS {
            continue;
        }
        let sinc = if offset.abs() < 1.0e-6 {
            1.0
        } else {
            let pi_offset = std::f32::consts::PI * offset;
            pi_offset.sin() / pi_offset
        };
        let window = 0.5 + 0.5 * (std::f32::consts::PI * offset / HRTF_SINC_RADIUS).cos();
        *out += gain * sinc * window;
    }
}

/// Builds a 128-tap binaural HRTF pair for the position at
/// `sample_rate`: the Woodworth/Duda-Martin ITD places the near ear
/// earlier (clamped to 40 samples so the 128-tap kernels still fit),
/// head shadow attenuates the far ear by up to 0.55, and an elevation-
/// dependent reflection adds the pinna cue. The pair is normalized by a
/// common peak so the interaural level difference is preserved. Returns
/// `None` for non-finite positions or unsupported sample rates.
pub fn binaural_kernel(x: f32, y: f32, z: f32, sample_rate: f64) -> Option<(Vec<f32>, Vec<f32>)> {
    let (azimuth, elevation) = spatial_angles(x, y, z)?;
    if !crate::dsp_limits::is_supported_sample_rate(sample_rate) {
        return None;
    }
    let azimuth_radians = azimuth.to_radians();
    let itd_seconds = (HEAD_RADIUS_METERS / SPEED_OF_SOUND_METERS_PER_SECOND)
        * (azimuth_radians.abs() + azimuth_radians.abs().sin());
    let itd_samples = (itd_seconds * sample_rate as f32).clamp(0.0, HRTF_MAX_ITD_SAMPLES);
    let right_side = azimuth >= 0.0;
    let left_delay = HRTF_CENTER_TAP
        - if right_side {
            -itd_samples * 0.5
        } else {
            itd_samples * 0.5
        };
    let right_delay = HRTF_CENTER_TAP
        - if right_side {
            itd_samples * 0.5
        } else {
            -itd_samples * 0.5
        };
    let shadow = azimuth_radians.abs().sin().clamp(0.0, 1.0) * 0.55;
    let (left_gain, right_gain) = if right_side {
        (1.0 - shadow, 1.0)
    } else {
        (1.0, 1.0 - shadow)
    };
    let elevation_norm = (elevation / 90.0).clamp(-1.0, 1.0);
    let reflection_gain = -0.3 * elevation_norm;
    let reflection_delay = (0.00015 + 0.0002 * elevation_norm.abs()) * sample_rate as f32;
    let mut left = vec![0.0f32; MAX_SPATIAL_HRTF_TAPS];
    let mut right = vec![0.0f32; MAX_SPATIAL_HRTF_TAPS];
    add_fractional_delay(&mut left, left_delay, left_gain);
    add_fractional_delay(&mut right, right_delay, right_gain);
    if reflection_gain != 0.0 {
        add_fractional_delay(
            &mut left,
            left_delay + reflection_delay,
            left_gain * reflection_gain,
        );
        add_fractional_delay(
            &mut right,
            right_delay + reflection_delay,
            right_gain * reflection_gain,
        );
    }
    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    if !peak.is_finite() || peak <= 1.0e-9 {
        return None;
    }
    for sample in left.iter_mut().chain(right.iter_mut()) {
        *sample = if sample.is_finite() {
            *sample / peak
        } else {
            0.0
        };
    }
    Some((left, right))
}

#[cfg(test)]
mod spatial_audio_tests {
    use super::*;

    #[test]
    fn layout_parsing_and_cycle_cover_the_matrix_names() {
        assert_eq!(SpatialLayout::parse("STÉRÉO"), None);
        assert_eq!(SpatialLayout::parse("stereo"), Some(SpatialLayout::Stereo));
        assert_eq!(
            SpatialLayout::parse(" 5.1 "),
            Some(SpatialLayout::FiveDotOne)
        );
        assert_eq!(
            SpatialLayout::parse("7.1.4"),
            Some(SpatialLayout::SevenDotOneDotFour)
        );
        assert_eq!(
            SpatialLayout::parse("atmos"),
            Some(SpatialLayout::SevenDotOneDotFour)
        );
        assert_eq!(SpatialLayout::parse("9.1.6"), None);
        let mut layout = SpatialLayout::Stereo;
        for expected in [
            SpatialLayout::Quad,
            SpatialLayout::FiveDotOne,
            SpatialLayout::SevenDotOne,
            SpatialLayout::SevenDotOneDotFour,
            SpatialLayout::Stereo,
        ] {
            layout = layout.next();
            assert_eq!(layout, expected);
        }
    }

    #[test]
    fn stereo_balance_and_surround_heights_route_energy_to_the_right_speakers() {
        let (center, azimuth, elevation) =
            speaker_gains(SpatialLayout::Stereo, 0.0, 100.0, 0.0).expect("center");
        assert_eq!(azimuth, 0.0);
        assert_eq!(elevation, 0.0);
        assert!((center[0].1 - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-5);
        assert!((center[1].1 - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-5);

        let (right, azimuth, _) =
            speaker_gains(SpatialLayout::Stereo, 100.0, 0.0, 0.0).expect("right");
        assert!((azimuth - 90.0).abs() < 1.0e-4);
        assert!(right[0].1.abs() < 1.0e-5);
        assert!((right[1].1 - 1.0).abs() < 1.0e-5);

        let (left_surround, _, _) =
            speaker_gains(SpatialLayout::FiveDotOne, -98.0, -20.0, 0.0).expect("left side");
        let left_surround_gain = left_surround
            .iter()
            .find(|(name, _)| *name == "Ls")
            .expect("Ls")
            .1;
        let left_front_gain = left_surround
            .iter()
            .find(|(name, _)| *name == "L")
            .expect("L")
            .1;
        assert!(
            left_surround_gain > left_front_gain * 4.0,
            "Ls {left_surround_gain} vs L {left_front_gain}"
        );
        let lfe_gain = left_surround
            .iter()
            .find(|(name, _)| *name == "LFE")
            .expect("LFE")
            .1;
        assert_eq!(lfe_gain, 0.0);

        let (height, _, elevation) =
            speaker_gains(SpatialLayout::SevenDotOneDotFour, 0.0, 1.0, 100.0).expect("overhead");
        assert!((elevation - 89.4).abs() < 1.0, "elevation {elevation}");
        let top_left = height
            .iter()
            .find(|(name, _)| *name == "Ltf")
            .expect("Ltf")
            .1;
        let top_right = height
            .iter()
            .find(|(name, _)| *name == "Rtf")
            .expect("Rtf")
            .1;
        let front_left = height.iter().find(|(name, _)| *name == "L").expect("L").1;
        assert!(
            top_left > 0.45 && top_right > 0.45,
            "top {top_left}/{top_right}"
        );
        assert!(top_left > front_left * 4.0);

        assert!(spatial_angles(f32::NAN, 0.0, 0.0).is_none());
        assert!(speaker_gains(SpatialLayout::Stereo, 0.0, f32::INFINITY, 0.0).is_none());
    }

    #[test]
    fn binaural_kernel_carries_itd_ild_and_elevation_cues() {
        let (center_left, center_right) =
            binaural_kernel(0.0, 100.0, 0.0, 48_000.0).expect("center kernel");
        assert_eq!(center_left, center_right, "center must be symmetric");
        assert_eq!(center_left.len(), MAX_SPATIAL_HRTF_TAPS);

        let peak_index = |kernel: &[f32]| -> usize {
            kernel
                .iter()
                .enumerate()
                .fold((0usize, 0.0f32), |(best, best_value), (index, value)| {
                    if value.abs() > best_value {
                        (index, value.abs())
                    } else {
                        (best, best_value)
                    }
                })
                .0
        };
        let peak = |kernel: &[f32]| -> f32 {
            kernel
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
        };

        // Source on the right: the right ear arrives first and louder.
        let (right_left, right_right) =
            binaural_kernel(100.0, 0.0, 0.0, 48_000.0).expect("right kernel");
        assert!(peak_index(&right_right) < peak_index(&right_left));
        assert!(peak(&right_right) > peak(&right_left) * 1.5);
        // Source on the left mirrors the interaural difference.
        let (left_left, left_right) =
            binaural_kernel(-100.0, 0.0, 0.0, 48_000.0).expect("left kernel");
        assert!(peak_index(&left_left) < peak_index(&left_right));
        assert!(peak(&left_left) > peak(&left_right) * 1.5);
        assert_eq!(left_right.len(), MAX_SPATIAL_HRTF_TAPS);

        // Elevation adds the pinna reflection: the overhead kernel
        // differs from the horizontal one on both ears.
        let (up_left, up_right) =
            binaural_kernel(0.0, 0.0, 100.0, 48_000.0).expect("overhead kernel");
        assert_ne!(up_left, center_left);
        assert_eq!(up_left, up_right, "overhead stays left/right symmetric");
        assert!(up_left.iter().all(|sample| sample.is_finite()));

        assert!(binaural_kernel(f32::NAN, 0.0, 0.0, 48_000.0).is_none());
        assert!(binaural_kernel(0.0, 100.0, 0.0, 1_000.0).is_none());
    }
}
