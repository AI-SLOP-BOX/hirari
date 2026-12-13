//! Bounded classical center-channel stem separation prototype
//! (batch 553).
//!
//! Splits a stereo mix into a centered "vocal" stem and an
//! accompaniment residual with a short-time Fourier soft
//! mask: per bin, center-ness combines inter-channel balance
//! and phase coherence, raised to a power. The accompaniment
//! is the exact spectral residual, so vocal + accompaniment
//! reconstructs the mix. This is a deterministic DSP
//! prototype — NOT an AI multi-stem separator (no drums /
//! bass / other planes, no model). Batch 554 wires it as an
//! explicit offline file separation
//! (`HirariCore::separate_center_stems_diagnostic_json`);
//! it is still not part of the bounce/stems UI.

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
