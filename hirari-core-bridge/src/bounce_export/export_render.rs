use crate::loudness_analyzer::LoudnessAnalyzerEngine;
use crate::master_meter::TruePeakOversampler;

/// Returns an interleaved frame range for selection/loop exports without
/// mutating the source render buffer.
pub fn select_frame_range(
    samples: &[f32],
    channels: u16,
    start_frame: usize,
    end_frame: usize,
) -> Result<Vec<f32>, WavExportError> {
    if channels == 0 || !samples.len().is_multiple_of(channels as usize) {
        return Err(WavExportError::IncompleteFrame);
    }
    let total_frames = samples.len() / channels as usize;
    if start_frame > end_frame || end_frame > total_frames {
        return Err(WavExportError::InvalidTask);
    }
    Ok(samples[start_frame * channels as usize..end_frame * channels as usize].to_vec())
}

/// Applies deterministic peak normalization and optional triangular dither in
/// the offline export path. The audio callback never calls this function.
pub fn prepare_export_buffer(
    samples: &[f32],
    bit_depth: u32,
    normalize_peak: bool,
    dither: bool,
) -> Result<Vec<f32>, WavExportError> {
    if samples.is_empty() {
        return Err(WavExportError::EmptyBuffer);
    }
    if !matches!(bit_depth, 16 | 24 | 32) {
        return Err(WavExportError::UnsupportedFormat);
    }
    if samples.iter().any(|sample| !sample.is_finite()) {
        return Err(WavExportError::NonFiniteSample);
    }
    let peak = samples
        .iter()
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
    let gain = if normalize_peak && peak > 0.0 {
        1.0 / peak
    } else {
        1.0
    };
    Ok(apply_gain_and_dither(samples, bit_depth, gain, dither))
}

fn apply_gain_and_dither(samples: &[f32], bit_depth: u32, gain: f32, dither: bool) -> Vec<f32> {
    let step = 1.0 / (1u64 << (bit_depth - 1)) as f32;
    let mut state = 0x0A0A_2026_u64;
    let mut output = Vec::with_capacity(samples.len());
    for sample in samples {
        let noise = if dither && bit_depth < 32 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let a = ((state >> 32) as u32) as f32 / u32::MAX as f32;
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let b = ((state >> 32) as u32) as f32 / u32::MAX as f32;
            (a - b) * step
        } else {
            0.0
        };
        output.push((sample * gain + noise).clamp(-1.0, 1.0));
    }
    output
}

/// Measures BS.1770 gated integrated loudness for mono/stereo interleaved
/// offline export buffers. Buffers shorter than one 400 ms gate block or
/// with more than two channels have no supported measurement and return
/// `None`.
pub fn integrated_lufs_for_export(samples: &[f32], channels: u16, sample_rate: u32) -> Option<f32> {
    measure_export_loudness(samples, channels, sample_rate).map(|(integrated, _true_peak_db)| integrated)
}

/// Cumulative true peak (dBTP) of a mono/stereo interleaved offline
/// export buffer: the shared 4× FIR oversampler's maximum over the
/// whole buffer, from an independent oversampler instance (the same
/// estimator as the master meter's cumulative peak and the
/// unmeasurable fallback below, sample-peak floored). The gated
/// analyzer's per-block Catmull-Rom estimate is deliberately not
/// used here: the two estimators disagree by tenths of a dB (more
/// at high frequencies), and a bounce ceiling judged by one
/// estimator must not publish over a ceiling stated in the other.
/// Same `None` conditions as [`integrated_lufs_for_export`].
pub fn true_peak_for_export(samples: &[f32], channels: u16, sample_rate: u32) -> Option<f32> {
    measure_export_loudness(samples, channels, sample_rate).map(|(_integrated, true_peak_db)| true_peak_db)
}

/// One analyzer pass returning `(integrated LUFS, cumulative true peak
/// dBTP)`. The integrated value is the analyzer's gated loudness,
/// bit-identical to measuring loudness alone (the analyzer is fed
/// the same 4096-frame blocks in the same order); the true peak is
/// one extra FIR pass per measured export over the same
/// deinterleaved planes, fed whole-buffer to a fresh
/// [`TruePeakOversampler`] (no 4096-boundary lookahead truncation,
/// and for mono the duplicated right lane cannot change the
/// maximum). Mono is measured as dual-mono for loudness, exactly
/// as the integrated measurement has always done.
fn measure_export_loudness(
    samples: &[f32],
    channels: u16,
    sample_rate: u32,
) -> Option<(f32, f32)> {
    if samples.is_empty()
        || !matches!(channels, 1 | 2)
        || !(8_000..=384_000).contains(&sample_rate)
        || !samples.len().is_multiple_of(channels as usize)
        || samples.iter().any(|sample| !sample.is_finite())
    {
        return None;
    }
    let frames = samples.len() / channels as usize;
    if (frames as f64) < (0.4 * f64::from(sample_rate)) {
        return None;
    }
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    if channels == 1 {
        left.extend_from_slice(samples);
        right.extend_from_slice(samples);
    } else {
        for frame in samples.chunks_exact(2) {
            left.push(frame[0]);
            right.push(frame[1]);
        }
    }
    let mut analyzer = LoudnessAnalyzerEngine::new(f64::from(sample_rate));
    for (left_block, right_block) in left.chunks(4096).zip(right.chunks(4096)) {
        // Per-block Catmull-Rom true peak in these metrics is
        // intentionally dropped: the bounce ceiling is judged by
        // the FIR oversampler below (see `true_peak_for_export`).
        let _ = analyzer.process(left_block, right_block);
    }
    let mut oversampler = TruePeakOversampler::new();
    let (block_peak_l, block_peak_r) = oversampler.process_block(&left, &right);
    let true_peak_db = 20.0_f32 * (block_peak_l.max(block_peak_r) + 1.0e-12_f32).log10();
    if !true_peak_db.is_finite() {
        return None;
    }
    Some((analyzer.integrated_lufs(), true_peak_db))
}

/// Oversampled (4× FIR) true-peak maximum, linear, over an interleaved
/// buffer of any channel count: the shared
/// [`TruePeakOversampler`] (the same coefficients/history/sanitising
/// as the master meter's cumulative true peak), fed one channel pair
/// at a time as deinterleaved planes. The oversampler's two lanes are
/// processed independently, so pairing arbitrary neighbour channels
/// (and silence for an odd trailing channel) loses nothing — every
/// channel's oversampled peak, floored by its sample peak, enters the
/// maximum. Unlike the gated measurement this needs no minimum
/// duration and no channel-count limit, which is why the unmeasurable
/// fallback can bound true peak with it. Cost: two planes are
/// allocated (one frame-count each, reused per pair) and the FIR runs
/// its 4 phases × 12 taps per channel-frame, once per fallback export.
fn oversampled_true_peak_linear(samples: &[f32], channels: u16) -> f32 {
    let channels = channels as usize;
    if channels == 0 || samples.is_empty() {
        return 0.0;
    }
    let frames = samples.len() / channels;
    if frames == 0 {
        return 0.0;
    }
    let mut peak = 0.0_f32;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for first in (0..channels).step_by(2) {
        left.clear();
        left.extend((0..frames).map(|frame| samples[frame * channels + first]));
        right.clear();
        if first + 1 < channels {
            let second = first + 1;
            right.extend((0..frames).map(|frame| samples[frame * channels + second]));
        } else {
            right.resize(frames, 0.0);
        }
        let mut oversampler = TruePeakOversampler::new();
        let (block_left, block_right) = oversampler.process_block(&left, &right);
        peak = peak.max(block_left).max(block_right);
    }
    peak
}

/// Fallback true-peak ceiling for loudness-normalized exports whose
/// target matches no [`crate::loudness::LoudnessPreset`] (see
/// [`loudness_ceiling_for_target`]): the −1 dBTP ceiling of the
/// Streaming/EBU R128/Japanese presets.
pub const EXPORT_LOUDNESS_CEILING_DBTP: f32 = -1.0;

/// Rounding/dither guard subtracted from the ceiling when capping the
/// normalization gain. The gain is computed from the cumulative true
/// peak of the shared FIR oversampler on both the measurable and
/// the unmeasurable-fallback paths (the same estimator as the
/// master meter's cumulative peak), so in float the post-gain true
/// peak lands exactly at the applied cap; PCM quantization (≤½ LSB)
/// and optional dither noise (≈1 LSB) can only move it by a small
/// fraction of this guard at any programme level that reaches the
/// ceiling, keeping the published true peak at or below the preset
/// ceiling by construction. Declared residual: this guard does not
/// cover any theoretical delta between the 4× FIR estimator and an
/// external true-peak meter — both bounce paths now judge the
/// ceiling with the one estimator, so no internal estimator
/// disagreement remains for it to cover.
pub const EXPORT_LOUDNESS_GUARD_DB: f32 = 0.05;

/// Ceiling for a loudness target with no preset attached: the
/// [`crate::loudness::LoudnessPreset`] table's ceiling for that target.
/// Presets sharing a target resolve to the *strictest* (minimum)
/// ceiling among them — −24 LUFS therefore yields ATSC A/85's
/// −2.0 dBTP, never the Japanese Broadcast −1.0 — so a target-only
/// caller can never publish over any preset ceiling that its target
/// names. The cost is declared: a Japanese Broadcast job driven
/// through a target-only path caps 1 dB earlier than its preset
/// allows (compliant, possibly quieter when ceiling-bound); callers
/// holding the preset itself use
/// [`prepare_loudness_normalized_export_buffer_with_ceiling`] with
/// `preset.limits().1`. Targets matching no preset fall back to
/// [`EXPORT_LOUDNESS_CEILING_DBTP`].
pub fn loudness_ceiling_for_target(target_lufs: f32) -> f32 {
    let mut ceiling: Option<f32> = None;
    for preset in crate::loudness::LoudnessPreset::ALL {
        let (target, preset_ceiling) = preset.limits();
        if (target - target_lufs).abs() < 0.001 {
            ceiling = Some(match ceiling {
                Some(current) => current.min(preset_ceiling),
                None => preset_ceiling,
            });
        }
    }
    ceiling.unwrap_or(EXPORT_LOUDNESS_CEILING_DBTP)
}

/// Applies broadcast loudness normalization for an offline export buffer:
/// the rendered buffer is measured (BS.1770 gated integrated plus
/// cumulative FIR-oversampled true peak), then a single whole-file gain —
/// the loudness delta (`target − integrated`) capped by the
/// [`EXPORT_LOUDNESS_GUARD_DB`]-guarded ceiling headroom
/// (`ceiling − true peak`) — is multiplied into a copy. This is
/// gain-apply on the exported copy only: no re-render, and the source
/// buffer (the project render) is never mutated. The applied gain is
/// clamped to the same −60..=+24 dB range the delivery normalization
/// has always enforced.
///
/// Honest refusals and fallbacks:
/// * a silent buffer (zero peak, at or under the −70 LUFS gated floor)
///   has no programme to normalize and returns
///   [`WavExportError::SilentBuffer`] instead of a dishonest success;
/// * buffers the gated analyzer cannot measure (more than two channels,
///   under one 400 ms gate block, or integrated outside the measurable
///   range) fall back to peak normalization to the same ceiling — a
///   peak result, not a LUFS result, kept so multichannel and
///   short-programme exports never fail merely for their format. The
///   fallback bounds the oversampled (4× FIR) true peak minus
///   [`EXPORT_LOUDNESS_GUARD_DB`], not the sample peak: the shared
///   oversampler is duration- and channel-count-agnostic (unlike the
///   gated analyzer), so inter-sample overshoot cannot publish over
///   the ceiling on this path either.
pub fn prepare_loudness_normalized_export_buffer_with_ceiling(
    samples: &[f32],
    bit_depth: u32,
    sample_rate: u32,
    channels: u16,
    target_lufs: f32,
    ceiling_dbtp: f32,
    dither: bool,
) -> Result<Vec<f32>, WavExportError> {
    prepare_loudness_normalized_export_buffer_inner(
        samples,
        bit_depth,
        sample_rate,
        channels,
        target_lufs,
        ceiling_dbtp,
        dither,
        false,
    )
    .map(|(prepared, _outcome)| prepared)
}

/// Achieved outcome of a loudness normalization, carried to callers
/// that report what actually happened to the audio (the single-WAV
/// bounce caption) instead of only the gain that was applied:
///
/// * `applied_db` is the whole-file gain that was multiplied in.
/// * `achieved_lufs` is the integrated loudness after that gain on
///   the measurable path — the estimate `integrated_before +
///   applied_db` (exact only while the gain leaves gated-block
///   membership unchanged), or, from
///   [`normalize_wav_file_loudness_measured`] (the single-WAV settle
///   path), the loudness remeasured on the gained samples — or
///   `None` when the programme could not be measured at all.
/// * `ceiling_capped` is true when the requested loudness delta did
///   not fully apply because the gain was capped: the ceiling
///   headroom was the binding constraint in ordinary programmes
///   (`min(requested, headroom)` picked the headroom), or the
///   −60..=+24 dB gain clamp bound the result at the extremes. On
///   this path `achieved_lufs` falls short of the target (for an
///   upward normalization) and a caption must not claim the target
///   was reached.
/// * `peak_normalized_fallback` is true when the gated analyzer
///   could not measure the programme (under one 400 ms gate block,
///   more than two channels, or an integrated reading outside the
///   measurable range) and the unmeasurable fallback peak-normalized
///   the oversampled true peak to `ceiling_dbtp` minus
///   [`EXPORT_LOUDNESS_GUARD_DB`] instead. Loudness was never measured
///   on this path, so no LUFS claim of any kind is honest — but the
///   peak claim is a true-peak claim on both paths.
/// * `ceiling_dbtp` is the true-peak ceiling the gain was bounded by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoudnessNormalizeOutcome {
    pub applied_db: f32,
    pub achieved_lufs: Option<f32>,
    pub ceiling_capped: bool,
    pub peak_normalized_fallback: bool,
    pub ceiling_dbtp: f32,
}

/// [`prepare_loudness_normalized_export_buffer_with_ceiling`] plus the
/// [`LoudnessNormalizeOutcome`]: prepared samples and what the
/// normalization actually achieved.
pub fn prepare_loudness_normalized_export_buffer_with_ceiling_and_outcome(
    samples: &[f32],
    bit_depth: u32,
    sample_rate: u32,
    channels: u16,
    target_lufs: f32,
    ceiling_dbtp: f32,
    dither: bool,
) -> Result<(Vec<f32>, LoudnessNormalizeOutcome), WavExportError> {
    prepare_loudness_normalized_export_buffer_inner(
        samples,
        bit_depth,
        sample_rate,
        channels,
        target_lufs,
        ceiling_dbtp,
        dither,
        false,
    )
}

/// Measure-only loudness outcome for one export buffer: the exact
/// [`LoudnessNormalizeOutcome`] (applied gain, achieved estimate,
/// ceiling-capped and peak-fallback flags, ceiling) that
/// [`prepare_loudness_normalized_export_buffer_with_ceiling_and_outcome`]
/// would return for the same samples, WITHOUT materializing the
/// gained copy. The outcome fields depend only on the original
/// buffer's gated integrated loudness and cumulative true peak (or,
/// on the unmeasurable fallback, its oversampled peak), so the
/// shared plan computes them identically and the caller — a
/// caption-only recompute on a poll thread — never pays for a
/// second full-buffer gain copy that the settle then discards.
/// Validation and refusal (`SilentBuffer`, unsupported, …) match
/// the prepare path exactly; the estimate-form achieved loudness
/// (`integrated + applied_db`) is reported, never a remeasure.
pub fn measure_loudness_normalized_export_outcome_with_ceiling(
    samples: &[f32],
    bit_depth: u32,
    sample_rate: u32,
    channels: u16,
    target_lufs: f32,
    ceiling_dbtp: f32,
) -> Result<LoudnessNormalizeOutcome, WavExportError> {
    loudness_normalized_export_plan(
        samples,
        bit_depth,
        sample_rate,
        channels,
        target_lufs,
        ceiling_dbtp,
    )
    .map(|(_gain, outcome)| outcome)
}

/// [`measure_loudness_normalized_export_outcome_with_ceiling`] with
/// the ceiling derived from the target via
/// [`loudness_ceiling_for_target`] — the measure-only counterpart
/// of [`prepare_loudness_normalized_export_buffer_with_outcome`]
/// (same ceiling, same flags, no gained buffer).
pub fn measure_loudness_normalized_export_outcome(
    samples: &[f32],
    bit_depth: u32,
    sample_rate: u32,
    channels: u16,
    target_lufs: f32,
) -> Result<LoudnessNormalizeOutcome, WavExportError> {
    measure_loudness_normalized_export_outcome_with_ceiling(
        samples,
        bit_depth,
        sample_rate,
        channels,
        target_lufs,
        loudness_ceiling_for_target(target_lufs),
    )
}

/// [`prepare_loudness_normalized_export_buffer`] plus the
/// [`LoudnessNormalizeOutcome`], with the ceiling derived from the
/// target via [`loudness_ceiling_for_target`].
pub fn prepare_loudness_normalized_export_buffer_with_outcome(
    samples: &[f32],
    bit_depth: u32,
    sample_rate: u32,
    channels: u16,
    target_lufs: f32,
    dither: bool,
) -> Result<(Vec<f32>, LoudnessNormalizeOutcome), WavExportError> {
    prepare_loudness_normalized_export_buffer_with_ceiling_and_outcome(
        samples,
        bit_depth,
        sample_rate,
        channels,
        target_lufs,
        loudness_ceiling_for_target(target_lufs),
        dither,
    )
}

/// [`prepare_loudness_normalized_export_buffer_with_ceiling`] with the
/// ceiling derived from the target via [`loudness_ceiling_for_target`]
/// (the strictest preset ceiling naming that target, −1 dBTP
/// fallback). This is the signature the queue settle paths were built
/// against: they carry only `lufs_target`, so the preset table lookup
/// happens here, once, instead of in every caller.
pub fn prepare_loudness_normalized_export_buffer(
    samples: &[f32],
    bit_depth: u32,
    sample_rate: u32,
    channels: u16,
    target_lufs: f32,
    dither: bool,
) -> Result<Vec<f32>, WavExportError> {
    prepare_loudness_normalized_export_buffer_with_ceiling(
        samples,
        bit_depth,
        sample_rate,
        channels,
        target_lufs,
        loudness_ceiling_for_target(target_lufs),
        dither,
    )
}

/// Shared loudness plan: validates the buffer exactly as the
/// prepare path always has, then returns the linear gain to apply
/// together with the estimate-form outcome. Both the prepare inner
/// (which multiplies the gain into a copy, optionally remeasuring
/// the achieved loudness on that copy) and the measure-only entry
/// points (which discard the gain) go through this one computation,
/// so their applied gain / flags / achieved estimate cannot drift.
/// Bit depth and dither affect only the copy a caller makes, never
/// the plan, so they are not parameters here beyond validation.
fn loudness_normalized_export_plan(
    samples: &[f32],
    bit_depth: u32,
    sample_rate: u32,
    channels: u16,
    target_lufs: f32,
    ceiling_dbtp: f32,
) -> Result<(f32, LoudnessNormalizeOutcome), WavExportError> {
    if samples.is_empty() {
        return Err(WavExportError::EmptyBuffer);
    }
    if !matches!(bit_depth, 16 | 24 | 32) {
        return Err(WavExportError::UnsupportedFormat);
    }
    if channels == 0 || !samples.len().is_multiple_of(channels as usize) {
        return Err(WavExportError::IncompleteFrame);
    }
    if !(8_000..=384_000).contains(&sample_rate) || !target_lufs.is_finite() {
        return Err(WavExportError::InvalidSampleRate);
    }
    if !(-120.0..=0.0).contains(&target_lufs)
        || !ceiling_dbtp.is_finite()
        || !(-20.0..=0.0).contains(&ceiling_dbtp)
    {
        return Err(WavExportError::UnsupportedFormat);
    }
    if samples.iter().any(|sample| !sample.is_finite()) {
        return Err(WavExportError::NonFiniteSample);
    }
    let peak = samples
        .iter()
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
    if peak == 0.0 {
        return Err(WavExportError::SilentBuffer);
    }
    if let Some((integrated, true_peak_db)) = measure_export_loudness(samples, channels, sample_rate)
    {
        // The gated silence floor (−70 LUFS, judged exactly as the
        // master preset math judges it) is a sentinel for "no programme
        // measured", not a level to scale up.
        if integrated <= -69.9 {
            return Err(WavExportError::SilentBuffer);
        }
        if integrated.is_finite() && integrated <= 24.0 {
            // Loudness delta capped by true-peak ceiling headroom,
            // minus the rounding/dither guard: post-gain true peak is
            // `true_peak_db + applied_db` ≤ ceiling by construction.
            let requested_db = target_lufs - integrated;
            let headroom_db = ceiling_dbtp - EXPORT_LOUDNESS_GUARD_DB - true_peak_db;
            let applied_db = requested_db.min(headroom_db).clamp(-60.0, 24.0);
            let gain = 10f32.powf(applied_db / 20.0);
            if gain.is_finite() && gain > 0.0 {
                // `applied_db != requested_db` is exactly "the
                // requested delta did not fully apply": `min` picked
                // the ceiling headroom, or the clamp bound the
                // result. The achieved loudness here is the estimate
                // `integrated + applied_db` — exact only while the
                // gain leaves gated-block membership unchanged
                // (blocks crossing the −70 LUFS absolute gate change
                // the survivor set, and thus the gated mean, by more
                // than the gain). The measured variant (single-WAV
                // settle only) pays one extra analyzer pass over the
                // gained samples and reports the remeasured value
                // instead; flags are unaffected.
                let outcome = LoudnessNormalizeOutcome {
                    applied_db,
                    achieved_lufs: Some(integrated + applied_db),
                    ceiling_capped: (applied_db - requested_db).abs() > 1e-6,
                    peak_normalized_fallback: false,
                    ceiling_dbtp,
                };
                return Ok((gain, outcome));
            }
        }
    }
    // Unmeasurable fallback (see the doc comment): peak-normalize to the
    // loudness ceiling rather than to 0 dBFS, so the fallback can never
    // publish a hotter peak than the measured path allows. The bound
    // peak is the oversampled true peak (the gated analyzer's
    // duration/channel constraints do not apply to the FIR
    // oversampler, and its block maximum is floored by the sample
    // peak, so `bound_peak >= peak > 0` here), with the same
    // rounding/dither guard as the measured path. Like the previous
    // sample-peak fallback this gain carries no −60..=+24 dB clamp:
    // peak-normalizing a short or multichannel programme to the
    // guarded ceiling is the fallback's whole job, and the guard —
    // not a gain range — is what keeps its published true peak at or
    // below the ceiling.
    let oversampled_peak = oversampled_true_peak_linear(samples, channels);
    let bound_peak = if oversampled_peak > 0.0 {
        oversampled_peak
    } else {
        peak
    };
    let ceiling_linear = 10f32.powf((ceiling_dbtp - EXPORT_LOUDNESS_GUARD_DB) / 20.0);
    let gain = ceiling_linear / bound_peak;
    let applied_db = ceiling_dbtp - EXPORT_LOUDNESS_GUARD_DB - 20.0 * bound_peak.log10();
    let outcome = LoudnessNormalizeOutcome {
        applied_db,
        achieved_lufs: None,
        ceiling_capped: false,
        peak_normalized_fallback: true,
        ceiling_dbtp,
    };
    Ok((gain, outcome))
}

fn prepare_loudness_normalized_export_buffer_inner(
    samples: &[f32],
    bit_depth: u32,
    sample_rate: u32,
    channels: u16,
    target_lufs: f32,
    ceiling_dbtp: f32,
    dither: bool,
    remeasure_achieved: bool,
) -> Result<(Vec<f32>, LoudnessNormalizeOutcome), WavExportError> {
    let (gain, mut outcome) = loudness_normalized_export_plan(
        samples,
        bit_depth,
        sample_rate,
        channels,
        target_lufs,
        ceiling_dbtp,
    )?;
    let prepared = apply_gain_and_dither(samples, bit_depth, gain, dither);
    if remeasure_achieved && !outcome.peak_normalized_fallback {
        if let Some((remeasured, _true_peak_db)) =
            measure_export_loudness(&prepared, channels, sample_rate)
        {
            outcome.achieved_lufs = Some(remeasured);
        }
        // Unreachable by construction (the gained buffer satisfies
        // every precondition the first measure just met); keep the
        // estimate rather than inventing a reading.
    }
    Ok((prepared, outcome))
}

/// Loudness-normalizes an already-published WAV file in place and
/// returns the [`LoudnessNormalizeOutcome`] (applied gain, achieved
/// loudness when measurable, ceiling-capped and unmeasured-fallback
/// flags): decode → measure (gated integrated
/// + cumulative FIR true peak) → ceiling-capped whole-file gain → atomic
/// rewrite at the decoded bit depth (16/24/32). This is the settle
/// step for bounce paths that publish a WAV first (single Mix/Cycle,
/// WAV queue jobs): the project render is already on disk, so the
/// normalization gain lands on the exported file only and never on
/// project/master state.
///
/// Container semantics: a RIFF/RF64 file is rewritten as RIFF PCM via
/// [`write_wav_pcm`] at the decoded depth — a 32-bit IEEE-float bounce
/// therefore republishes as PCM32 (samples preserved through the gain;
/// post-gain peaks sit at or below the ceiling, so no float-only
/// range is lost). A WAVE64 file, detected by its RIFF/WAVE GUIDs
/// rather than by suffix, is decoded with [`read_wave64_float32`] and
/// rewritten in place as WAVE64 float32 via [`write_wave64_float32`],
/// keeping the 64-bit container the bounce published instead of
/// refusing the settle step. A [`WavExportError::SilentBuffer`]
/// refusal likewise writes nothing: the published file is left
/// byte-identical for the caller to report or remove.
///
/// The returned `achieved_lufs` is the estimate form
/// (`integrated_before + applied_db`); see
/// [`normalize_wav_file_loudness_measured`] for the remeasured form
/// the single-WAV caption uses.
pub fn normalize_wav_file_loudness(
    path: &Path,
    target_lufs: f32,
    ceiling_dbtp: f32,
) -> Result<LoudnessNormalizeOutcome, WavExportError> {
    normalize_wav_file_loudness_inner(path, target_lufs, ceiling_dbtp, false)
}

/// [`normalize_wav_file_loudness`] with the achieved loudness
/// remeasured: after the gain lands on the decoded samples, the
/// gained buffer runs through the analyzer a second time and the
/// outcome carries that measured integrated loudness instead of the
/// `integrated_before + applied_db` estimate. The estimate is exact
/// only while the gain leaves gated-block membership unchanged —
/// quiet blocks straddling the −70 LUFS absolute gate (or the
/// relative gate it feeds) can move the true gated result by LU when
/// they cross, exactly the programmes a 0.1-precision caption must
/// not misdescribe. Flags (`ceiling_capped`,
/// `peak_normalized_fallback`) are computed exactly as in the
/// estimate form; only the achieved number's source changes.
///
/// Cost, declared: one extra full analysis pass over the gained
/// samples. That is why this form exists only for the single-WAV
/// settle path, whose caption prints the achieved loudness — queue
/// and encoder settle paths keep [`normalize_wav_file_loudness`]'s
/// estimate and pay nothing. (Queue completion captions do print
/// the outcome suffix from that estimate, so the absolute-gate
/// drift above applies to them in the same declared way; the
/// single-WAV caption is the only remeasured one.)
pub fn normalize_wav_file_loudness_measured(
    path: &Path,
    target_lufs: f32,
    ceiling_dbtp: f32,
) -> Result<LoudnessNormalizeOutcome, WavExportError> {
    normalize_wav_file_loudness_inner(path, target_lufs, ceiling_dbtp, true)
}

/// True when `path` opens with the WAVE64 RIFF/WAVE GUID pair. The
/// shared RIFF decoder cannot re-read WAVE64, so the loudness settle
/// sniffs the GUIDs (never the suffix) and routes such files through
/// the bounded WAVE64 reader/writer instead. An unreadable or short
/// file reads as false, leaving the generic decode to report it.
fn path_is_wave64_container(path: &Path) -> bool {
    use std::io::Read as _;
    const RIFF_GUID: [u8; 16] = [
        0x52, 0x49, 0x46, 0x46, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1, 0x00,
        0x00,
    ];
    const WAVE_GUID: [u8; 16] = [
        0x57, 0x41, 0x56, 0x45, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1, 0x00,
        0x00,
    ];
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0u8; 40];
    if file.read_exact(&mut header).is_err() {
        return false;
    }
    header[0..16] == RIFF_GUID && header[24..40] == WAVE_GUID
}

fn normalize_wav_file_loudness_inner(
    path: &Path,
    target_lufs: f32,
    ceiling_dbtp: f32,
    remeasure_achieved: bool,
) -> Result<LoudnessNormalizeOutcome, WavExportError> {
    let wave64_container = path_is_wave64_container(path);
    let (samples, decoded_rate, decoded_channels, bits_per_sample) = if wave64_container {
        let (rate, channels, samples) = read_wave64_float32(path)?;
        (samples, f64::from(rate), u32::from(channels), 32)
    } else {
        crate::preview_audio_runtime::decode_audio_channels(path)
            .map_err(WavExportError::Io)?
    };
    if !decoded_rate.is_finite()
        || decoded_rate.round() < 8_000.0
        || decoded_rate.round() > 384_000.0
    {
        return Err(WavExportError::InvalidSampleRate);
    }
    let sample_rate = decoded_rate.round() as u32;
    let channels = u16::try_from(decoded_channels).map_err(|_| WavExportError::InvalidChannelCount)?;
    if !matches!(bits_per_sample, 16 | 24 | 32) {
        return Err(WavExportError::UnsupportedFormat);
    }
    let (prepared, outcome) = prepare_loudness_normalized_export_buffer_inner(
        &samples,
        bits_per_sample,
        sample_rate,
        channels,
        target_lufs,
        ceiling_dbtp,
        false,
        remeasure_achieved,
    )?;
    if wave64_container {
        write_wave64_float32(path, &prepared, sample_rate, channels)?;
    } else {
        write_wav_pcm(path, &prepared, sample_rate, channels, bits_per_sample)?;
    }
    Ok(outcome)
}

/// Writes one validated file per stem. A stem is published only after its
/// own atomic WAV write succeeds; a missing or invalid stem aborts the batch.
pub fn export_stems_to_wav(
    output_dir: &Path,
    stems: &[(String, Vec<f32>)],
    sample_rate: u32,
    channels: u16,
    bit_depth: u32,
    normalize_peak: bool,
    dither: bool,
) -> Result<Vec<std::path::PathBuf>, WavExportError> {
    if !output_dir.is_dir() || stems.is_empty() {
        return Err(WavExportError::InvalidPath);
    }
    let mut paths = Vec::with_capacity(stems.len());
    let mut used_names = std::collections::HashSet::with_capacity(stems.len());
    for (name, samples) in stems {
        let base_name: String = name
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                    character
                } else {
                    '_'
                }
            })
            .collect();
        if base_name.is_empty() {
            return Err(WavExportError::InvalidPath);
        }
        let mut safe_name = base_name.clone();
        let mut suffix = 2usize;
        while !used_names.insert(safe_name.clone())
            || output_dir.join(format!("{safe_name}.wav")).exists()
        {
            safe_name = format!("{base_name}_{suffix}");
            suffix += 1;
        }
        let prepared = match prepare_export_buffer(samples, bit_depth, normalize_peak, dither) {
            Ok(prepared) => prepared,
            Err(error) => {
                for path in &paths {
                    let _ = std::fs::remove_file(path);
                }
                return Err(error);
            }
        };
        let path = output_dir.join(format!("{safe_name}.wav"));
        if let Err(error) = write_wav_pcm(&path, &prepared, sample_rate, channels, bit_depth) {
            for prior in &paths {
                let _ = std::fs::remove_file(prior);
            }
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        paths.push(path);
    }
    Ok(paths)
}

/// Exports a completed interleaved render buffer through the existing WAV writer.
///
/// `renderer_connected` is intentionally explicit: an unconnected renderer must
/// never be reported as a successful export merely because a destination path is
/// available. This function is for an offline/export worker, not an audio callback.
pub fn export_interleaved_buffer_to_wav(
    path: &Path,
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
    renderer_connected: bool,
) -> Result<(), WavExportError> {
    export_interleaved_buffer_to_wav_with_format(
        path,
        samples,
        sample_rate,
        channels,
        16,
        false,
        renderer_connected,
    )
}

/// Publishes a completed render as PCM16 AIFF from an export worker.
pub fn export_interleaved_buffer_to_aiff(
    path: &Path,
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
    renderer_connected: bool,
) -> Result<(), WavExportError> {
    if !renderer_connected {
        return Err(WavExportError::RendererNotConnected);
    }
    write_aiff_pcm16(path, samples, sample_rate, channels)
}

/// Encodes a completed render as FLAC through the installed FFmpeg tool.
/// The intermediate WAV is private and removed on every exit path; the FLAC
/// destination is considered published only after FFmpeg exits successfully.
pub fn export_interleaved_buffer_to_flac(
    path: &Path,
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
    renderer_connected: bool,
) -> Result<(), WavExportError> {
    if !renderer_connected {
        return Err(WavExportError::RendererNotConnected);
    }
    if path.as_os_str().is_empty() {
        return Err(WavExportError::InvalidPath);
    }
    let temporary = path.with_extension(format!("flac-input-{}.wav", std::process::id()));
    write_wav_pcm16(&temporary, samples, sample_rate, channels)?;
    let _output_lock = match OutputPublicationLock::acquire(path) {
        Ok(lock) => lock,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
    };
    let result = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(&temporary)
        .args(["-codec:a", "flac", "-blocksize", "4096"])
        .arg(path)
        .status()
        .map_err(|error| WavExportError::Io(error.to_string()))
        .and_then(|status| {
            if status.success() {
                Ok(())
            } else {
                Err(WavExportError::Io("ffmpeg FLAC encoding failed".into()))
            }
        });
    let _ = fs::remove_file(&temporary);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}
