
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
            // Batch 578: sharpened from 2.0 after SDR-benchmark
            // sweeps (power 3/6/10 measured; 6 kept as the
            // balance point vs. synthetic overfitting).
            power: 6.0,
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
/// `sample_rate` must be in the supported range, like
/// [`separate_four_stems`].
pub fn separate_center_stems(
    samples: &[f32],
    sample_rate: f64,
    options: &CenterSeparationOptions,
) -> Result<(Vec<f32>, Vec<f32>), String> {
    if samples.len() % 2 != 0 {
        return Err("center separation: interleaved stereo needs an even sample count".to_owned());
    }
    // Refuse out-of-range rates up front, like the shared spec and the
    // WAV writers callers publish through, instead of running the
    // separation and failing only at the write.
    if !crate::dsp_limits::is_supported_sample_rate(sample_rate) {
        return Err(
            "center separation: sample rate is outside the supported range".to_owned(),
        );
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
/// bass (<=150 Hz, tapering to 350 Hz — batch 578), then drums (onset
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
    // Refuse out-of-range rates up front, like the shared spec and the
    // WAV writers every caller publishes through, instead of running the
    // separation and failing only at the write.
    if !crate::dsp_limits::is_supported_sample_rate(sample_rate) {
        return Err(
            "four-stem separation: sample rate is outside the supported range".to_owned(),
        );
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
    // Bass-band magnitude ring for the low-onset transfer
    // (batch 577): kick attacks live under the bass taper, so
    // the transient part of the bass plane moves to drums.
    // Batch 582: this ring stays short (2) — swept lengths
    // 1/2/3/4/8 on the SDR benchmark; the residual ring above
    // keeping 4 preserves click concentration.
    let mut bass_history: Vec<Vec<f32>> = vec![vec![0.0f32; n]; 2];
    let mut bass_hist_pos = 0usize;
    let mut bass_filled = 0usize;
    let mut cur_bass_mag = vec![0.0f32; n];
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
            let bass_mask = if freq <= 150.0 {
                1.0
            } else if freq >= 350.0 {
                0.0
            } else {
                ((350.0 - freq) / 200.0) as f32
            };
            let (lr, li) = (re_l[k], im_l[k]);
            let (rr, ri) = (re_r[k], im_r[k]);
            bass_l[k] = lr * bass_mask;
            bass_li[k] = li * bass_mask;
            bass_r[k] = rr * bass_mask;
            bass_ri[k] = ri * bass_mask;
            // Batch 577: transfer the onset (transient) part of
            // the bass plane to drums — kick attacks sit under
            // the bass taper while sustained bass tones have a
            // near-zero onset after their first frames.
            let bass_mag =
                (bass_l[k] * bass_l[k] + bass_li[k] * bass_li[k]).sqrt()
                    + (bass_r[k] * bass_r[k] + bass_ri[k] * bass_ri[k]).sqrt();
            cur_bass_mag[k] = bass_mag;
            let bass_onset = if bass_filled == 0 {
                0.0
            } else {
                let min_prev = bass_history[..bass_filled]
                    .iter()
                    .map(|frame| frame[k])
                    .fold(f32::INFINITY, f32::min);
                ((bass_mag - min_prev) / (bass_mag + 1.0e-12)).clamp(0.0, 1.0)
            };
            let (mut tl, mut tli, mut tr, mut tri) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            if bass_onset > 0.0 {
                tl = bass_l[k] * bass_onset;
                tli = bass_li[k] * bass_onset;
                tr = bass_r[k] * bass_onset;
                tri = bass_ri[k] * bass_onset;
                let keep = 1.0 - bass_onset;
                bass_l[k] *= keep;
                bass_li[k] *= keep;
                bass_r[k] *= keep;
                bass_ri[k] *= keep;
            }
            let (rl, rli) = (lr - bass_l[k] - tl, li - bass_li[k] - tli);
            let (rr2, rri) = (rr - bass_r[k] - tr, ri - bass_ri[k] - tri);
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
            } else if freq >= 4000.0 {
                1.0
            } else {
                ((freq - 500.0) / 3500.0) as f32
            };
            let drum_mask = onset * taper;
            dre_l[k] = rl * drum_mask + tl;
            dim_l[k] = rli * drum_mask + tli;
            dre_r[k] = rr2 * drum_mask + tr;
            dim_r[k] = rri * drum_mask + tri;
            // Only the HF drum share leaves the residual here;
            // the transferred low part was never in it.
            let (ol, oli) = (rl - (dre_l[k] - tl), rli - (dim_l[k] - tli));
            let (or_, ori) = (rr2 - (dre_r[k] - tr), rri - (dim_r[k] - tri));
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
        bass_history[bass_hist_pos].copy_from_slice(&cur_bass_mag);
        hist_pos = (hist_pos + 1) % rem_history.len();
        hist_filled = (hist_filled + 1).min(rem_history.len());
        bass_hist_pos = (bass_hist_pos + 1) % bass_history.len();
        bass_filled = (bass_filled + 1).min(bass_history.len());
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
