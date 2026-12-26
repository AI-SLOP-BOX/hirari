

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
            separate_center_stems(&mix, 48_000.0, &CenterSeparationOptions::default())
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
            separate_center_stems(&mix, 48_000.0, &CenterSeparationOptions::default())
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

    /// Builds a realistic synthetic mixture with ground-truth
    /// stems (batch 577 SDR benchmark): harmonic bass line,
    /// harmonic vocal melody (centered), kick+hat drums
    /// (centered), detuned pad + side tone as "other".
    /// Returns `(mix, bass, drums, vocals, other)` interleaved
    /// stereo at 48 kHz.
    fn realistic_mixture() -> (Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>) {
        let frames = 32_768usize;
        let segment = 8_192usize;
        let mut bass = vec![0.0f32; frames * 2];
        let mut drums = vec![0.0f32; frames * 2];
        let mut kick_stem = vec![0.0f32; frames * 2];
        let mut hat_stem = vec![0.0f32; frames * 2];
        let mut vocals = vec![0.0f32; frames * 2];
        let mut other = vec![0.0f32; frames * 2];
        let bass_roots = [2.0f64, 2.0, 3.0, 4.0];
        let vocal_notes = [24.0f64, 32.0, 28.0, 36.0];
        let pad_bins = [12.0f64, 16.0, 19.0];
        let fade = |index: usize, seg: usize| -> f64 {
            let local = index - seg * segment;
            let attack = (local as f64 / 256.0).min(1.0);
            let release = (((segment - local) as f64) / 256.0).min(1.0);
            attack.min(release)
        };
        let mut noise_state = 0x2545_F491u32;
        let mut prev_noise = 0.0f32;
        let mut next_noise = || {
            noise_state ^= noise_state << 13;
            noise_state ^= noise_state >> 17;
            noise_state ^= noise_state << 5;
            (noise_state >> 8) as f32 / 16_777_216.0 - 1.0
        };
        let mut kick_phase = 0.0f64;
        for i in 0..frames {
            let t = i as f64;
            let seg = i / segment;
            let env = fade(i, seg);
            let rb = bass_roots[seg % 4];
            let bass_v = env
                * (0.5 * (2.0 * std::f64::consts::PI * rb * t / 2048.0).sin()
                    + 0.28 * (2.0 * std::f64::consts::PI * 2.0 * rb * t / 2048.0).sin()
                    + 0.14 * (2.0 * std::f64::consts::PI * 3.0 * rb * t / 2048.0).sin());
            let vb = vocal_notes[seg % 4];
            let vocal_v = env
                * (0.35 * (2.0 * std::f64::consts::PI * vb * t / 2048.0).sin()
                    + 0.18 * (2.0 * std::f64::consts::PI * 2.0 * vb * t / 2048.0).sin()
                    + 0.10 * (2.0 * std::f64::consts::PI * 3.0 * vb * t / 2048.0).sin()
                    + 0.06 * (2.0 * std::f64::consts::PI * 4.0 * vb * t / 2048.0).sin());
            // Kick every 4096 frames, hats 2048 after each kick.
            let kick_age = i % 4096;
            let kick_freq = 48.0 + 92.0 * (-(kick_age as f64) / 900.0).exp();
            kick_phase += 2.0 * std::f64::consts::PI * kick_freq / 48_000.0;
            let kick_v = 0.7 * kick_phase.sin() * (-(kick_age as f64) / 2600.0).exp();
            let hat_age = (i + 2048) % 4096;
            let raw = next_noise();
            let hat_v = if hat_age < 1200 {
                (f64::from(raw) - f64::from(prev_noise)) * 0.5
                    * (-(hat_age as f64) / 400.0).exp()
                    * 0.3
            } else {
                0.0
            };
            prev_noise = raw;
            let drum_v = kick_v + hat_v;
            let mut pad_l = 0.0f64;
            let mut pad_r = 0.0f64;
            for &pb in &pad_bins {
                pad_l += 0.12 * (2.0 * std::f64::consts::PI * pb * 1.004 * t / 2048.0).sin();
                pad_r += 0.12 * (2.0 * std::f64::consts::PI * pb * 0.996 * t / 2048.0).sin();
            }
            let side = 0.10 * (2.0 * std::f64::consts::PI * 48.0 * t / 2048.0).sin();
            bass[2 * i] = bass_v as f32;
            bass[2 * i + 1] = bass_v as f32;
            drums[2 * i] = drum_v as f32;
            drums[2 * i + 1] = drum_v as f32;
            kick_stem[2 * i] = kick_v as f32;
            kick_stem[2 * i + 1] = kick_v as f32;
            hat_stem[2 * i] = hat_v as f32;
            hat_stem[2 * i + 1] = hat_v as f32;
            vocals[2 * i] = vocal_v as f32;
            vocals[2 * i + 1] = vocal_v as f32;
            other[2 * i] = (pad_l + side) as f32;
            other[2 * i + 1] = (pad_r - side) as f32;
        }
        let mut mix = vec![0.0f32; frames * 2];
        for i in 0..mix.len() {
            mix[i] = bass[i] + drums[i] + vocals[i] + other[i];
        }
        (mix, bass, drums, vocals, other, kick_stem, hat_stem)
    }

    fn stem_sdr_db(target: &[f32], estimate: &[f32]) -> f64 {
        let mut signal = 0.0f64;
        let mut error = 0.0f64;
        for (&t, &e) in target.iter().zip(estimate.iter()) {
            signal += f64::from(t) * f64::from(t);
            let diff = f64::from(t) - f64::from(e);
            error += diff * diff;
        }
        10.0 * (signal / error.max(1.0e-30)).log10()
    }

    #[test]
    #[ignore = "SDR benchmark: run explicitly with --ignored --nocapture"]
    fn realistic_mixture_sdr_benchmark() {
        // Batch 577: reproducible SDR table for the classical
        // separator on a realistic synthetic mixture. Floors in
        // the companion test below pin these numbers.
        let (mix, bass_t, drums_t, vocals_t, other_t, kick_t, hat_t) = realistic_mixture();
        let planes = separate_four_stems(&mix, 48_000.0, &CenterSeparationOptions::default())
            .expect("separation succeeds");
        let sdr_bass = stem_sdr_db(&bass_t, &planes.bass);
        let sdr_drums = stem_sdr_db(&drums_t, &planes.drums);
        let sdr_vocals = stem_sdr_db(&vocals_t, &planes.vocals);
        let sdr_other = stem_sdr_db(&other_t, &planes.other);
        // Per-part capture gains: regression of (estimate minus
        // the sibling ground truth) onto each drum part inside
        // its own windows (kick attacks / hat bursts).
        let capture_gain = |estimate: &[f32], sibling: &[f32], target: &[f32], windows: &[(usize, usize)]| -> f64 {
            let mut num = 0.0f64;
            let mut den = 0.0f64;
            for &(lo, hi) in windows {
                for i in lo * 2..hi * 2 {
                    let residual = f64::from(estimate[i]) - f64::from(sibling[i]);
                    let t = f64::from(target[i]);
                    num += residual * t;
                    den += t * t;
                }
            }
            num / den.max(1.0e-30)
        };
        let frames = kick_t.len() / 2;
        let kick_windows: Vec<(usize, usize)> = (0..frames / 4096)
            .map(|k| (k * 4096, (k * 4096 + 1200).min(frames)))
            .collect();
        let hat_windows: Vec<(usize, usize)> = (0..frames / 4096)
            .map(|k| (k * 4096 + 2048, (k * 4096 + 3248).min(frames)))
            .collect();
        let kick_gain = capture_gain(&planes.drums, &hat_t, &kick_t, &kick_windows);
        let hat_gain = capture_gain(&planes.drums, &kick_t, &hat_t, &hat_windows);
        let mean = (sdr_bass + sdr_drums + sdr_vocals + sdr_other) / 4.0;
        eprintln!("sdr-parts: kick gain {kick_gain:.3}, hat gain {hat_gain:.3}");
        eprintln!(
            "sdr-benchmark: bass {sdr_bass:.2} dB, drums {sdr_drums:.2} dB, vocals {sdr_vocals:.2} dB, other {sdr_other:.2} dB, mean {mean:.2} dB"
        );
    }

    #[test]
    fn realistic_mixture_sdr_stays_above_the_batch577_floors() {
        // Batch 577/578/582/596: pin the measured SDRs (bass 6.34 dB,
        // drums 3.23 dB, vocals 11.04 dB, other 5.45 dB on the
        // realistic mixture) with ~1 dB of margin, and pin the
        // exact-sum invariant the low-onset transfer relies on.
        let (mix, bass_t, drums_t, vocals_t, other_t, kick_t, hat_t) = realistic_mixture();
        let planes = separate_four_stems(&mix, 48_000.0, &CenterSeparationOptions::default())
            .expect("separation succeeds");
        let mut max_err = 0.0f32;
        for i in 0..mix.len() {
            let sum = planes.bass[i] + planes.drums[i] + planes.vocals[i] + planes.other[i];
            max_err = max_err.max((sum - mix[i]).abs());
        }
        assert!(max_err < 1.0e-4, "planes must sum to the mix: {max_err}");
        let sdr_bass = stem_sdr_db(&bass_t, &planes.bass);
        let sdr_drums = stem_sdr_db(&drums_t, &planes.drums);
        let sdr_vocals = stem_sdr_db(&vocals_t, &planes.vocals);
        let sdr_other = stem_sdr_db(&other_t, &planes.other);
        eprintln!(
            "sdr-pin: bass {sdr_bass:.2}, drums {sdr_drums:.2}, vocals {sdr_vocals:.2}, other {sdr_other:.2}"
        );
        assert!(sdr_bass > 5.5, "bass SDR {sdr_bass} dB");
        assert!(sdr_drums > 2.4, "drums SDR {sdr_drums} dB");
        assert!(sdr_vocals > 10.0, "vocals SDR {sdr_vocals} dB");
        assert!(sdr_other > 4.8, "other SDR {sdr_other} dB");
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
            separate_center_stems(&silence, 48_000.0, &CenterSeparationOptions::default())
                .expect("silence separates");
        assert!(vocal.iter().all(|v| *v == 0.0));
        assert!(accompaniment.iter().all(|v| *v == 0.0));
        assert!(
            separate_center_stems(&[0.0], 48_000.0, &CenterSeparationOptions::default()).is_err()
        );
        assert!(separate_center_stems(
            &silence,
            48_000.0,
            &CenterSeparationOptions {
                fft_size: 1000,
                ..CenterSeparationOptions::default()
            }
        )
        .is_err());
        assert!(separate_center_stems(
            &silence,
            48_000.0,
            &CenterSeparationOptions {
                fft_size: 128,
                ..CenterSeparationOptions::default()
            }
        )
        .is_err());
        assert!(separate_center_stems(
            &silence,
            48_000.0,
            &CenterSeparationOptions {
                hop: 0,
                ..CenterSeparationOptions::default()
            }
        )
        .is_err());
        assert_eq!(
            separate_center_stems(&[], 48_000.0, &CenterSeparationOptions::default())
                .expect("empty separates"),
            (Vec::new(), Vec::new())
        );
    }

    #[test]
    fn four_stem_separation_refuses_rates_outside_the_shared_range() {
        // Empty input still exercises the entrance gate: refusal happens
        // before any separation work, and in-range bounds separate empty.
        for rejected in [0.0, -1.0, 100.0, 7_999.9, 384_000.1, f64::NAN, f64::INFINITY] {
            assert!(
                separate_four_stems(&[], rejected, &CenterSeparationOptions::default())
                    .is_err(),
                "{rejected} must be refused"
            );
        }
        for accepted in [8_000.0, 48_000.0, 384_000.0] {
            assert!(
                separate_four_stems(&[], accepted, &CenterSeparationOptions::default()).is_ok(),
                "{accepted} must be accepted"
            );
        }
    }

    #[test]
    fn center_separation_refuses_rates_outside_the_shared_range() {
        // Empty input still exercises the entrance gate: refusal happens
        // before any separation work, and in-range bounds separate empty.
        for rejected in [0.0, -1.0, 100.0, 7_999.9, 384_000.1, f64::NAN, f64::INFINITY] {
            assert!(
                separate_center_stems(&[], rejected, &CenterSeparationOptions::default())
                    .is_err(),
                "{rejected} must be refused"
            );
        }
        for accepted in [8_000.0, 48_000.0, 384_000.0] {
            assert!(
                separate_center_stems(&[], accepted, &CenterSeparationOptions::default()).is_ok(),
                "{accepted} must be accepted"
            );
        }
    }
}
