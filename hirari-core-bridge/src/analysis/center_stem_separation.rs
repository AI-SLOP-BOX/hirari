//! Bounded classical center-channel stem separation prototype
//! (batch 553).
//!
//! Splits a stereo mix into a centered "vocal" stem and an
//! accompaniment residual with a short-time Fourier soft
//! mask: per bin, center-ness combines inter-channel balance
//! and phase coherence, raised to a power. The accompaniment
//! is the exact spectral residual, so vocal + accompaniment
//! reconstructs the mix. This is a deterministic DSP
//! prototype — NOT an AI multi-stem separator (no model).
//! Batch 554 wires the two-stem form as an explicit offline
//! file separation (`HirariCore::separate_center_stems_diagnostic_json`).
//! Batch 555 extends the same STFT machinery to four planes
//! (bass -> drums -> vocal -> other spectral masks, exact
//! residual sum) and wires it into the stem-separator
//! registry's heuristic path for stereo inputs; it is still
//! not part of the bounce/stems UI.

/// Options for [`separate_center_stems`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CenterSeparationOptions {
    /// FFT frame size; must be a power of two >= 256.
    pub fft_size: usize,
    /// Hop between analysis frames; must be in `1..=fft_size`.
    pub hop: usize,
    /// Center-mask sharpness exponent (higher = tighter center).
    pub power: f32,
}

impl Default for CenterSeparationOptions {
    fn default() -> Self {
        Self {
            fft_size: 2048,
            hop: 512,
            power: 2.0,
        }
    }
}

/// Iterative radix-2 FFT over separate real/imaginary buffers.
fn fft_in_place(re: &mut [f32], im: &mut [f32], inverse: bool) {
    let n = re.len();
    // Bit-reversal permutation.
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let ang = 2.0 * std::f64::consts::PI / len as f64 * if inverse { 1.0 } else { -1.0 };
        let (wre, wim) = (ang.cos() as f32, ang.sin() as f32);
        let mut i = 0usize;
        while i < n {
            let (mut cwr, mut cwi) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let u = i + k;
                let v = i + k + len / 2;
                let (xr, xi) = (re[v] * cwr - im[v] * cwi, re[v] * cwi + im[v] * cwr);
                re[v] = re[u] - xr;
                im[v] = im[u] - xi;
                re[u] += xr;
                im[u] += xi;
                let (nr, ni) = (cwr * wre - cwi * wim, cwr * wim + cwi * wre);
                cwr = nr;
                cwi = ni;
            }
            i += len;
        }
        len *= 2;
    }
    if inverse {
        let scale = 1.0 / n as f32;
        for v in re.iter_mut().chain(im.iter_mut()) {
            *v *= scale;
        }
    }
}

/// Separates interleaved stereo samples into
/// `(vocal, accompaniment)` interleaved stereo stems.
pub fn separate_center_stems(
    samples: &[f32],
    options: &CenterSeparationOptions,
) -> Result<(Vec<f32>, Vec<f32>), String> {
    if samples.len() % 2 != 0 {
        return Err("center separation: interleaved stereo needs an even sample count".to_owned());
    }
    let n = options.fft_size;
    if n < 256 || !n.is_power_of_two() {
        return Err(format!(
            "center separation: fft_size {n} must be a power of two >= 256"
        ));
    }
    if options.hop == 0 || options.hop > n {
        return Err(format!(
            "center separation: hop {} must be within 1..={n}",
            options.hop
        ));
    }
    if !options.power.is_finite() || options.power <= 0.0 {
        return Err("center separation: power must be finite and positive".to_owned());
    }
    let frames_in = samples.len() / 2;
    if frames_in == 0 {
        return Ok((Vec::new(), Vec::new()));
    }
    let hop = options.hop;
    let pad = n;
    let padded_len = frames_in + 2 * pad;
    let mut left = vec![0.0f32; padded_len];
    let mut right = vec![0.0f32; padded_len];
    for i in 0..frames_in {
        left[pad + i] = samples[2 * i];
        right[pad + i] = samples[2 * i + 1];
    }
    let window: Vec<f32> = (0..n)
        .map(|i| {
            let phase = 2.0 * std::f64::consts::PI * i as f64 / n as f64;
            (0.5 - 0.5 * phase.cos()) as f32
        })
        .collect();
    let mut vocal_l = vec![0.0f32; padded_len];
    let mut vocal_r = vec![0.0f32; padded_len];
    let mut acc_l = vec![0.0f32; padded_len];
    let mut acc_r = vec![0.0f32; padded_len];
    let mut envelope = vec![0.0f32; padded_len];
    let (mut re_l, mut im_l) = (vec![0.0f32; n], vec![0.0f32; n]);
    let (mut re_r, mut im_r) = (vec![0.0f32; n], vec![0.0f32; n]);
    let (mut vre_l, mut vim_l) = (vec![0.0f32; n], vec![0.0f32; n]);
    let (mut vre_r, mut vim_r) = (vec![0.0f32; n], vec![0.0f32; n]);
    let mut start = 0usize;
    while start + n <= padded_len {
        for i in 0..n {
            let w = window[i];
            re_l[i] = left[start + i] * w;
            im_l[i] = 0.0;
            re_r[i] = right[start + i] * w;
            im_r[i] = 0.0;
        }
        fft_in_place(&mut re_l, &mut im_l, false);
        fft_in_place(&mut re_r, &mut im_r, false);
        for k in 0..n {
            let (lr, li) = (re_l[k], im_l[k]);
            let (rr, ri) = (re_r[k], im_r[k]);
            let ml = (lr * lr + li * li).sqrt();
            let mr = (rr * rr + ri * ri).sqrt();
            let balance = 1.0 - (ml - mr).abs() / (ml + mr + 1.0e-12);
            let coherence = ((lr * rr + li * ri) / (ml * mr + 1.0e-12)).clamp(0.0, 1.0);
            let mask = (balance.clamp(0.0, 1.0) * coherence).powf(options.power);
            vre_l[k] = lr * mask;
            vim_l[k] = li * mask;
            vre_r[k] = rr * mask;
            vim_r[k] = ri * mask;
            // Accompaniment spectra = analysis minus masked
            // vocal, computed in the frequency domain BEFORE
            // any inverse transform.
            re_l[k] = lr - vre_l[k];
            im_l[k] = li - vim_l[k];
            re_r[k] = rr - vre_r[k];
            im_r[k] = ri - vim_r[k];
        }
        fft_in_place(&mut vre_l, &mut vim_l, true);
        fft_in_place(&mut vre_r, &mut vim_r, true);
        fft_in_place(&mut re_l, &mut im_l, true);
        fft_in_place(&mut re_r, &mut im_r, true);
        for i in 0..n {
            let w = window[i];
            let pos = start + i;
            vocal_l[pos] += vre_l[i] * w;
            vocal_r[pos] += vre_r[i] * w;
            acc_l[pos] += re_l[i] * w;
            acc_r[pos] += re_r[i] * w;
            envelope[pos] += w * w;
        }
        start += hop;
    }
    let finish = |plane_l: &[f32], plane_r: &[f32]| -> Vec<f32> {
        let mut out = vec![0.0f32; frames_in * 2];
        for i in 0..frames_in {
            let pos = pad + i;
            let env = envelope[pos];
            let norm = if env > 1.0e-8 { 1.0 / env } else { 0.0 };
            out[2 * i] = plane_l[pos] * norm;
            out[2 * i + 1] = plane_r[pos] * norm;
        }
        out
    };
    let vocal = finish(&vocal_l, &vocal_r);
    let accompaniment = finish(&acc_l, &acc_r);
    Ok((vocal, accompaniment))
}

/// Four classical stem planes, interleaved stereo each.
#[derive(Clone, Debug, PartialEq)]
pub struct FourStemPlanes {
    pub vocals: Vec<f32>,
    pub drums: Vec<f32>,
    pub bass: Vec<f32>,
    pub other: Vec<f32>,
}

/// Separates interleaved stereo into four classical planes
/// (batch 555) by sequential spectral masks over the mix:
/// bass (<=120 Hz, tapering to 250 Hz), then drums (onset
/// emphasis above 500 Hz, tapering in by 2 kHz) from the
/// residual, then vocal (center mask) from what remains,
/// with other as the exact residual. The four planes sum
/// back to the mix. Non-finite samples are treated as 0.
pub fn separate_four_stems(
    samples: &[f32],
    sample_rate: f64,
    options: &CenterSeparationOptions,
) -> Result<FourStemPlanes, String> {
    if samples.len() % 2 != 0 {
        return Err("four-stem separation: interleaved stereo needs an even sample count".to_owned());
    }
    if !sample_rate.is_finite() || sample_rate <= 0.0 {
        return Err("four-stem separation: sample rate must be finite and positive".to_owned());
    }
    let n = options.fft_size;
    if n < 256 || !n.is_power_of_two() {
        return Err(format!(
            "four-stem separation: fft_size {n} must be a power of two >= 256"
        ));
    }
    if options.hop == 0 || options.hop > n {
        return Err(format!(
            "four-stem separation: hop {} must be within 1..={n}",
            options.hop
        ));
    }
    if !options.power.is_finite() || options.power <= 0.0 {
        return Err("four-stem separation: power must be finite and positive".to_owned());
    }
    let frames_in = samples.len() / 2;
    if frames_in == 0 {
        return Ok(FourStemPlanes {
            vocals: Vec::new(),
            drums: Vec::new(),
            bass: Vec::new(),
            other: Vec::new(),
        });
    }
    let hop = options.hop;
    let pad = n;
    let padded_len = frames_in + 2 * pad;
    let mut left = vec![0.0f32; padded_len];
    let mut right = vec![0.0f32; padded_len];
    for i in 0..frames_in {
        let l = samples[2 * i];
        let r = samples[2 * i + 1];
        left[pad + i] = if l.is_finite() { l } else { 0.0 };
        right[pad + i] = if r.is_finite() { r } else { 0.0 };
    }
    let window: Vec<f32> = (0..n)
        .map(|i| {
            let phase = 2.0 * std::f64::consts::PI * i as f64 / n as f64;
            (0.5 - 0.5 * phase.cos()) as f32
        })
        .collect();
    let mut acc = vec![vec![0.0f32; padded_len]; 8];
    // acc order: vocal L/R, drums L/R, bass L/R, other L/R.
    let mut envelope = vec![0.0f32; padded_len];
    let mut re_l = vec![0.0f32; n];
    let mut im_l = vec![0.0f32; n];
    let mut re_r = vec![0.0f32; n];
    let mut im_r = vec![0.0f32; n];
    let mut vre_l = vec![0.0f32; n];
    let mut vim_l = vec![0.0f32; n];
    let mut vre_r = vec![0.0f32; n];
    let mut vim_r = vec![0.0f32; n];
    let mut dre_l = vec![0.0f32; n];
    let mut dim_l = vec![0.0f32; n];
    let mut dre_r = vec![0.0f32; n];
    let mut dim_r = vec![0.0f32; n];
    let mut bass_l = vec![0.0f32; n];
    let mut bass_r = vec![0.0f32; n];
    let mut bass_li = vec![0.0f32; n];
    let mut bass_ri = vec![0.0f32; n];
    let mut other_l = vec![0.0f32; n];
    let mut other_r = vec![0.0f32; n];
    let mut other_li = vec![0.0f32; n];
    let mut other_ri = vec![0.0f32; n];
    // Ring of the last 4 residual magnitude frames: drum
    // onsets measure against the running minimum (batch 555
    // refinement — a single previous frame underestimates
    // onsets smeared by Hann overlap).
    let mut rem_history: Vec<Vec<f32>> = vec![vec![0.0f32; n]; 4];
    let mut hist_pos = 0usize;
    let mut hist_filled = 0usize;
    let mut cur_rem_mag = vec![0.0f32; n];
    let mut start = 0usize;
    while start + n <= padded_len {
        for i in 0..n {
            let w = window[i];
            re_l[i] = left[start + i] * w;
            im_l[i] = 0.0;
            re_r[i] = right[start + i] * w;
            im_r[i] = 0.0;
        }
        fft_in_place(&mut re_l, &mut im_l, false);
        fft_in_place(&mut re_r, &mut im_r, false);
        for k in 0..n {
            let freq = (k.min(n - k) as f64) * sample_rate / n as f64;
            let bass_mask = if freq <= 120.0 {
                1.0
            } else if freq >= 250.0 {
                0.0
            } else {
                ((250.0 - freq) / 130.0) as f32
            };
            let (lr, li) = (re_l[k], im_l[k]);
            let (rr, ri) = (re_r[k], im_r[k]);
            bass_l[k] = lr * bass_mask;
            bass_li[k] = li * bass_mask;
            bass_r[k] = rr * bass_mask;
            bass_ri[k] = ri * bass_mask;
            let (rl, rli) = (lr - bass_l[k], li - bass_li[k]);
            let (rr2, rri) = (rr - bass_r[k], ri - bass_ri[k]);
            let rem_mag = (rl * rl + rli * rli).sqrt() + (rr2 * rr2 + rri * rri).sqrt();
            cur_rem_mag[k] = rem_mag;
            let onset = if hist_filled == 0 {
                0.0
            } else {
                let min_prev = rem_history[..hist_filled]
                    .iter()
                    .map(|frame| frame[k])
                    .fold(f32::INFINITY, f32::min);
                ((rem_mag - min_prev) / (rem_mag + 1.0e-12)).clamp(0.0, 1.0)
            };
            let taper = if freq <= 500.0 {
                0.0
            } else if freq >= 2000.0 {
                1.0
            } else {
                ((freq - 500.0) / 1500.0) as f32
            };
            let drum_mask = onset * taper;
            dre_l[k] = rl * drum_mask;
            dim_l[k] = rli * drum_mask;
            dre_r[k] = rr2 * drum_mask;
            dim_r[k] = rri * drum_mask;
            let (ol, oli) = (rl - dre_l[k], rli - dim_l[k]);
            let (or_, ori) = (rr2 - dre_r[k], rri - dim_r[k]);
            // Center mask on the remaining spectrum -> vocal;
            // other is whatever is left.
            let ml = (ol * ol + oli * oli).sqrt();
            let mr = (or_ * or_ + ori * ori).sqrt();
            let balance = 1.0 - (ml - mr).abs() / (ml + mr + 1.0e-12);
            let coherence = ((ol * or_ + oli * ori) / (ml * mr + 1.0e-12)).clamp(0.0, 1.0);
            let center_mask = (balance.clamp(0.0, 1.0) * coherence).powf(options.power);
            vre_l[k] = ol * center_mask;
            vim_l[k] = oli * center_mask;
            vre_r[k] = or_ * center_mask;
            vim_r[k] = ori * center_mask;
            other_l[k] = ol - vre_l[k];
            other_li[k] = oli - vim_l[k];
            other_r[k] = or_ - vre_r[k];
            other_ri[k] = ori - vim_r[k];
        }
        rem_history[hist_pos].copy_from_slice(&cur_rem_mag);
        hist_pos = (hist_pos + 1) % rem_history.len();
        hist_filled = (hist_filled + 1).min(rem_history.len());
        // Inverse-transform every plane spectrum.
        fft_in_place(&mut vre_l, &mut vim_l, true);
        fft_in_place(&mut vre_r, &mut vim_r, true);
        fft_in_place(&mut dre_l, &mut dim_l, true);
        fft_in_place(&mut dre_r, &mut dim_r, true);
        fft_in_place(&mut bass_l, &mut bass_li, true);
        fft_in_place(&mut bass_r, &mut bass_ri, true);
        fft_in_place(&mut other_l, &mut other_li, true);
        fft_in_place(&mut other_r, &mut other_ri, true);
        for i in 0..n {
            let w = window[i];
            let pos = start + i;
            acc[0][pos] += vre_l[i] * w;
            acc[1][pos] += vre_r[i] * w;
            acc[2][pos] += dre_l[i] * w;
            acc[3][pos] += dre_r[i] * w;
            acc[4][pos] += bass_l[i] * w;
            acc[5][pos] += bass_r[i] * w;
            acc[6][pos] += other_l[i] * w;
            acc[7][pos] += other_r[i] * w;
            envelope[pos] += w * w;
        }
        start += hop;
    }
    let finish = |plane_l: &[f32], plane_r: &[f32]| -> Vec<f32> {
        let mut out = vec![0.0f32; frames_in * 2];
        for i in 0..frames_in {
            let pos = pad + i;
            let env = envelope[pos];
            let norm = if env > 1.0e-8 { 1.0 / env } else { 0.0 };
            out[2 * i] = plane_l[pos] * norm;
            out[2 * i + 1] = plane_r[pos] * norm;
        }
        out
    };
    Ok(FourStemPlanes {
        vocals: finish(&acc[0], &acc[1]),
        drums: finish(&acc[2], &acc[3]),
        bass: finish(&acc[4], &acc[5]),
        other: finish(&acc[6], &acc[7]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_mix() -> Vec<f32> {
        // 16384 frames: center tone (bin 32 of 2048), side tone
        // (bin 96, opposite phase), left-only tone (bin 64).
        let frames = 16384usize;
        let mut out = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let t = i as f64;
            let center = (2.0 * std::f64::consts::PI * 32.0 * t / 2048.0).sin() as f32;
            let side = (2.0 * std::f64::consts::PI * 96.0 * t / 2048.0).sin() as f32;
            let left = (2.0 * std::f64::consts::PI * 64.0 * t / 2048.0).sin() as f32;
            out[2 * i] = center + side + left;
            out[2 * i + 1] = center - side;
        }
        out
    }

    fn goertzel_energy(samples: &[f32], channel: usize, bin: usize, n: usize) -> f64 {
        let mut re = 0.0f64;
        let mut im = 0.0f64;
        for (i, frame) in samples.chunks_exact(2).enumerate() {
            let phase = 2.0 * std::f64::consts::PI * bin as f64 * i as f64 / n as f64;
            re += f64::from(frame[channel]) * phase.cos();
            im -= f64::from(frame[channel]) * phase.sin();
        }
        re * re + im * im
    }

    fn band_energy(samples: &[f32], bin: usize) -> f64 {
        // Middle section avoids pad/edge effects.
        let frames = samples.len() / 2;
        let lo = frames / 4;
        let hi = frames - frames / 4;
        let slice = &samples[lo * 2..hi * 2];
        goertzel_energy(slice, 0, bin, 2048) + goertzel_energy(slice, 1, bin, 2048)
    }

    #[test]
    fn center_tone_goes_to_vocal_side_tone_to_accompaniment() {
        let mix = synthetic_mix();
        let (vocal, accompaniment) =
            separate_center_stems(&mix, &CenterSeparationOptions::default())
                .expect("separation succeeds");
        assert_eq!(vocal.len(), mix.len());
        assert_eq!(accompaniment.len(), mix.len());

        // Reconstruction: vocal + accompaniment == mix.
        let mut max_err = 0.0f32;
        for i in 0..mix.len() {
            max_err = max_err.max((vocal[i] + accompaniment[i] - mix[i]).abs());
        }
        assert!(max_err < 1.0e-4, "residual reconstruction error {max_err}");

        let v_center = band_energy(&vocal, 32);
        let a_center = band_energy(&accompaniment, 32);
        let v_side = band_energy(&vocal, 96);
        let a_side = band_energy(&accompaniment, 96);
        let center_ratio_db = 10.0 * (v_center / a_center.max(1.0e-30)).log10();
        let side_ratio_db = 10.0 * (a_side / v_side.max(1.0e-30)).log10();
        eprintln!(
            "center-sep: center vocal/acc {center_ratio_db:.1} dB, side acc/vocal {side_ratio_db:.1} dB, max_err {max_err:e}"
        );
        assert!(center_ratio_db > 13.0, "center tone favors vocal: {center_ratio_db} dB");
        assert!(side_ratio_db > 13.0, "side tone favors accompaniment: {side_ratio_db} dB");
    }

    #[test]
    fn duplicated_mono_goes_to_vocal() {
        let frames = 8192usize;
        let mut mix = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let v = (2.0 * std::f64::consts::PI * 40.0 * i as f64 / 2048.0).sin() as f32;
            mix[2 * i] = v;
            mix[2 * i + 1] = v;
        }
        let (vocal, accompaniment) =
            separate_center_stems(&mix, &CenterSeparationOptions::default())
                .expect("separation succeeds");
        let energy = |s: &[f32]| s.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>();
        let (ev, ea, em) = (energy(&vocal), energy(&accompaniment), energy(&mix));
        eprintln!(
            "center-sep mono: vocal/mix {:.3}, acc/mix {:.3}",
            ev / em,
            ea / em
        );
        assert!(ev / em > 0.9, "mono belongs to vocal");
        assert!(ea / em < 0.1, "little residual for mono");
    }

    #[test]
    fn four_stems_separate_synthetic_bands_and_clicks() {
        // Batch 555: centered bass tone (bin 2), centered vocal
        // tone (bin 32), opposite-phase side tone (bin 96) and
        // identical-channel noise clicks separate into their
        // planes; the four planes reconstruct the mix.
        let frames = 16384usize;
        let click_starts = [2048usize, 6144, 10240, 14336];
        let mut mix = vec![0.0f32; frames * 2];
        let mut noise_state = 0x1234_5678u32;
        for i in 0..frames {
            let t = i as f64;
            let bass = 0.5 * (2.0 * std::f64::consts::PI * 2.0 * t / 2048.0).sin();
            let vocal = 0.5 * (2.0 * std::f64::consts::PI * 32.0 * t / 2048.0).sin();
            let side = 0.5 * (2.0 * std::f64::consts::PI * 96.0 * t / 2048.0).sin();
            let mut click = 0.0f64;
            for &cs in &click_starts {
                if i >= cs && i < cs + 128 {
                    noise_state = noise_state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let n = ((noise_state >> 8) & 0xFFFF) as f64 / 32768.0 - 1.0;
                    click += n * (1.0 - (i - cs) as f64 / 128.0);
                }
            }
            mix[2 * i] = (bass + vocal + side + click) as f32;
            mix[2 * i + 1] = (bass + vocal - side + click) as f32;
        }
        let planes = separate_four_stems(
            &mix,
            48_000.0,
            &CenterSeparationOptions::default(),
        )
        .expect("four-stem separation succeeds");
        for plane in [&planes.vocals, &planes.drums, &planes.bass, &planes.other] {
            assert_eq!(plane.len(), mix.len());
        }
        let mut max_err = 0.0f32;
        for i in 0..mix.len() {
            let sum = planes.vocals[i] + planes.drums[i] + planes.bass[i] + planes.other[i];
            max_err = max_err.max((sum - mix[i]).abs());
        }
        assert!(max_err < 1.0e-3, "four-plane reconstruction error {max_err}");

        let db = |a: f64, b: f64| 10.0 * (a / b.max(1.0e-30)).log10();
        let (b_bass, b_voc, b_drum, b_oth) = (
            band_energy(&planes.bass, 2),
            band_energy(&planes.vocals, 2),
            band_energy(&planes.drums, 2),
            band_energy(&planes.other, 2),
        );
        let (v_bass, v_voc, v_drum, v_oth) = (
            band_energy(&planes.bass, 32),
            band_energy(&planes.vocals, 32),
            band_energy(&planes.drums, 32),
            band_energy(&planes.other, 32),
        );
        let (o_bass, o_voc, o_drum, o_oth) = (
            band_energy(&planes.bass, 96),
            band_energy(&planes.vocals, 96),
            band_energy(&planes.drums, 96),
            band_energy(&planes.other, 96),
        );
        eprintln!(
            "four-stem: bass@bin2 bass/vocal={:.1}dB bass/other={:.1}dB; vocal@bin32 voc/other={:.1}dB; other@bin96 oth/voc={:.1}dB oth/drum={:.1}dB; max_err={max_err:e}",
            db(b_bass, b_voc.max(b_oth)),
            db(b_bass, b_drum.max(b_oth)),
            db(v_voc, v_oth.max(v_bass)),
            db(o_oth, o_voc),
            db(o_oth, o_drum),
        );
        assert!(db(b_bass, b_voc) > 13.0 && db(b_bass, b_oth) > 13.0, "bass tone in bass plane");
        assert!(db(b_bass, b_drum) > 13.0, "bass tone not in drums");
        assert!(db(v_voc, v_oth) > 13.0 && db(v_voc, v_bass) > 13.0, "vocal tone in vocal plane");
        assert!(db(v_voc, v_drum) > 13.0, "vocal tone not in drums");
        assert!(db(o_oth, o_voc) > 13.0, "side tone in other plane");
        assert!(db(o_oth, o_drum) > 13.0, "side tone not in drums");

        // Click energy concentrates in the drums plane: most
        // of the drums plane's energy sits inside the click
        // windows, and in the high band (bin 512, where none of
        // the tones live) the drums plane dominates the vocal
        // plane inside those windows.
        // Click windows span the full analysis-frame support
        // around each burst (masking smears within the frame).
        let window_energy = |samples: &[f32]| -> f64 {
            let mut total = 0.0f64;
            for &cs in &click_starts {
                for i in cs.saturating_sub(1536)..(cs + 1664).min(frames) {
                    for ch in 0..2 {
                        let v = f64::from(samples[i * 2 + ch]);
                        total += v * v;
                    }
                }
            }
            total
        };
        let total_energy = |samples: &[f32]| -> f64 {
            samples.iter().map(|v| f64::from(*v) * f64::from(*v)).sum()
        };
        let click_band = |samples: &[f32], bin: usize| -> f64 {
            let mut total = 0.0f64;
            for &cs in &click_starts {
                let start = cs.saturating_sub(64);
                let end = (cs + 128 + 512).min(frames);
                for ch in 0..2 {
                    let (mut re, mut im) = (0.0f64, 0.0f64);
                    for (n, i) in (start..end).enumerate() {
                        let phase =
                            2.0 * std::f64::consts::PI * bin as f64 * n as f64 / 2048.0;
                        let v = f64::from(samples[i * 2 + ch]);
                        re += v * phase.cos();
                        im -= v * phase.sin();
                    }
                    total += re * re + im * im;
                }
            }
            total
        };
        let concentration =
            window_energy(&planes.drums) / total_energy(&planes.drums).max(1.0e-30);
        let hf_db = db(
            click_band(&planes.drums, 512),
            click_band(&planes.vocals, 512),
        );
        eprintln!(
            "four-stem clicks: drums concentration {concentration:.2}, HF drums/vocal {hf_db:.1} dB"
        );
        assert!(
            concentration > 0.6,
            "drums energy concentrates around clicks: {concentration}"
        );
        assert!(hf_db > 6.0, "click HF lands in drums plane: {hf_db} dB");
    }

    #[test]
    fn silence_and_validation() {
        let silence = vec![0.0f32; 4096];
        let (vocal, accompaniment) =
            separate_center_stems(&silence, &CenterSeparationOptions::default())
                .expect("silence separates");
        assert!(vocal.iter().all(|v| *v == 0.0));
        assert!(accompaniment.iter().all(|v| *v == 0.0));
        assert!(separate_center_stems(&[0.0], &CenterSeparationOptions::default()).is_err());
        assert!(separate_center_stems(
            &silence,
            &CenterSeparationOptions {
                fft_size: 1000,
                ..CenterSeparationOptions::default()
            }
        )
        .is_err());
        assert!(separate_center_stems(
            &silence,
            &CenterSeparationOptions {
                fft_size: 128,
                ..CenterSeparationOptions::default()
            }
        )
        .is_err());
        assert!(separate_center_stems(
            &silence,
            &CenterSeparationOptions {
                hop: 0,
                ..CenterSeparationOptions::default()
            }
        )
        .is_err());
        assert_eq!(
            separate_center_stems(&[], &CenterSeparationOptions::default())
                .expect("empty separates"),
            (Vec::new(), Vec::new())
        );
    }
}
