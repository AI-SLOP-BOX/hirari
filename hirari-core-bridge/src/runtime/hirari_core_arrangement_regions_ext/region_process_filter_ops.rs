/// Second-order RBJ biquad applied to one interleaved span in place.
fn biquad_filter_interleaved(
    interleaved: &mut [f32],
    channels: usize,
    span: usize,
    sample_rate: f64,
    cutoff_hz: f64,
    mode: RegionFilterMode,
) -> Result<(), &'static str> {
    if channels == 0 || span == 0 {
        return Ok(());
    }
    if interleaved.len() != span * channels {
        return Err("region_audio_read_failed");
    }
    if !sample_rate.is_finite()
        || !(8_000.0..=384_000.0).contains(&sample_rate)
        || !cutoff_hz.is_finite()
        || !(20.0..=20_000.0).contains(&cutoff_hz)
    {
        return Err("invalid_filter_cutoff");
    }
    let q = std::f64::consts::FRAC_1_SQRT_2;
    let w0 = 2.0 * std::f64::consts::PI * cutoff_hz / sample_rate;
    let (sin, cos) = w0.sin_cos();
    let alpha = sin / (2.0 * q);
    let (b0, b1, b2) = match mode {
        RegionFilterMode::HighPass => ((1.0 + cos) * 0.5, -(1.0 + cos), (1.0 + cos) * 0.5),
        RegionFilterMode::LowPass => ((1.0 - cos) * 0.5, 1.0 - cos, (1.0 - cos) * 0.5),
        RegionFilterMode::BandPass => (alpha, 0.0, -alpha),
        RegionFilterMode::Notch => (1.0, -2.0 * cos, 1.0),
    };
    let a0 = 1.0 + alpha;
    let a1 = -2.0 * cos;
    let a2 = 1.0 - alpha;
    let b0 = (b0 / a0) as f32;
    let b1 = (b1 / a0) as f32;
    let b2 = (b2 / a0) as f32;
    let a1 = (a1 / a0) as f32;
    let a2 = (a2 / a0) as f32;
    let mut z1 = vec![0.0f32; channels];
    let mut z2 = vec![0.0f32; channels];
    for frame in 0..span {
        for channel in 0..channels {
            let index = frame * channels + channel;
            let x = if interleaved[index].is_finite() {
                interleaved[index]
            } else {
                0.0
            };
            let y = b0 * x + z1[channel];
            z1[channel] = b1 * x - a1 * y + z2[channel];
            z2[channel] = b2 * x - a2 * y;
            interleaved[index] = if y.is_finite() { y } else { 0.0 };
        }
    }
    Ok(())
}

fn apply_filter_op(
    interleaved: &mut [f32],
    channels: usize,
    span: usize,
    sample_rate: f64,
    cutoff_hz: f64,
    mode: RegionFilterMode,
) -> Result<(), &'static str> {
    biquad_filter_interleaved(interleaved, channels, span, sample_rate, cutoff_hz, mode)
}


fn apply_time_stretch_op(
    interleaved: &mut Vec<f32>,
    channels: usize,
    span: &mut usize,
    sample_rate: f64,
    ratio: f32,
    outcome: &mut RegionProcessOutcome,
) -> Result<(), &'static str> {
    let peak = interleaved
        .iter()
        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    if !ratio.is_finite() || !(0.25..=4.0).contains(&ratio) || peak == 0.0 {
        return Ok(());
    }
    if (ratio - 1.0).abs() < 1.0e-6 {
        return Ok(());
    }
    if outcome.applied == 0 {
        outcome.peak_before = peak;
    }
    time_stretch_interleaved(interleaved, channels, *span, sample_rate, ratio)?;
    *span = interleaved.len() / channels;
    outcome.applied += 1;
    outcome.changed = true;
    Ok(())
}
