

    #[test]
    fn measurable_bounce_true_peak_uses_fir_not_analyzer_catmull() {
        // Quiet 1 kHz body carrying a 5 ms 12 kHz (sr/4) sine burst
        // at a 125° phase (generated in f64, as in the analysis
        // engine's cumulative-peak test): the samples miss the
        // waveform peaks, and the two estimators read the burst
        // differently — the analyzer's per-block Catmull-Rom sits at
        // the sample peak (≈−2.65 dBTP at amplitude 0.9) while the
        // shared 4× FIR oversampler reads ≈0.98 dB higher. The
        // bounce ceiling must be judged by the FIR reading: capping
        // by Catmull would apply ≈0.98 dB more gain and publish the
        // FIR true peak over the −1 dBTP ceiling. The burst is short
        // enough that the gated integrated loudness stays dominated
        // by the body, so only the ceiling can stop the gain-up to
        // the −14 LUFS target.
        let mut source = sine_programme(0.05);
        for (index, frame) in (48_000..48_240usize).enumerate() {
            let sample = (0.9_f64
                * (125.0_f64.to_radians() + std::f64::consts::FRAC_PI_2 * index as f64).sin())
                as f32;
            source[frame * 2] = sample;
            source[frame * 2 + 1] = sample;
        }
        // Pre-change estimator, replicated directly: cumulative max
        // of the analyzer's per-block Catmull-Rom true peak over the
        // same 4096-frame deinterleaved blocks the bounce measure
        // fed before this change.
        let left: Vec<f32> = source.chunks_exact(2).map(|frame| frame[0]).collect();
        let right: Vec<f32> = source.chunks_exact(2).map(|frame| frame[1]).collect();
        let mut analyzer = crate::loudness_analyzer::LoudnessAnalyzerEngine::new(48_000.0);
        let mut catmull_db = f32::NEG_INFINITY;
        for (left_block, right_block) in left.chunks(4096).zip(right.chunks(4096)) {
            catmull_db = catmull_db.max(analyzer.process(left_block, right_block).true_peak_db);
        }
        let direct_integrated = analyzer.integrated_lufs();
        let fir_db = oversampled_true_peak_db_for_test(&source, 2);
        assert!(
            fir_db > catmull_db + 0.5,
            "precondition: FIR true peak {fir_db} must clear the Catmull-Rom \
             estimate {catmull_db} by over 0.5 dB (guard is only 0.05 dB)"
        );
        // Integrated loudness is the analyzer's gated value and must
        // not move when only the true-peak estimator changes: equal
        // to a direct analyzer run bit-for-bit, and pinned to the
        // pre-change reading for this programme.
        let integrated_before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        assert_eq!(
            integrated_before, direct_integrated,
            "integrated loudness must stay the analyzer's gated value exactly"
        );
        const PINNED_INTEGRATED_LUFS: f32 = -17.198484;
        assert!(
            (integrated_before - PINNED_INTEGRATED_LUFS).abs() < 1e-3,
            "pinned integrated {PINNED_INTEGRATED_LUFS} LUFS (pre-change value), \
             got {integrated_before}"
        );
        // The production measure now reports the FIR estimator.
        let measured_true_peak = true_peak_for_export(&source, 2, 48_000).unwrap();
        assert!(
            (measured_true_peak - fir_db).abs() < 0.01,
            "bounce true peak {measured_true_peak} must match the independent \
             FIR oversampler {fir_db} (Catmull-Rom reads {catmull_db})"
        );
        let ceiling = -1.0_f32;
        let target = -14.0_f32;
        let headroom_db = ceiling - EXPORT_LOUDNESS_GUARD_DB - fir_db;
        assert!(
            target - integrated_before > headroom_db,
            "precondition: requested delta {} must exceed FIR headroom {headroom_db} \
             so the ceiling binds (integrated {integrated_before})",
            target - integrated_before
        );
        assert!(
            fir_db + (ceiling - EXPORT_LOUDNESS_GUARD_DB - catmull_db) > ceiling,
            "precondition: a Catmull-Rom-capped gain would publish the FIR peak \
             over the ceiling (FIR {fir_db}, Catmull-Rom {catmull_db})"
        );
        let (normalized, outcome) =
            prepare_loudness_normalized_export_buffer_with_ceiling_and_outcome(
                &source, 24, 48_000, 2, target, ceiling, false,
            )
            .unwrap();
        assert!(outcome.ceiling_capped, "outcome: {outcome:?}");
        assert!(!outcome.peak_normalized_fallback, "outcome: {outcome:?}");
        assert_eq!(outcome.ceiling_dbtp, ceiling);
        assert!(
            (outcome.applied_db - headroom_db).abs() < 1e-4,
            "applied {} must be the FIR headroom {headroom_db}",
            outcome.applied_db
        );
        let achieved = outcome
            .achieved_lufs
            .expect("measurable programme must report achieved loudness");
        assert!(
            (achieved - (integrated_before + outcome.applied_db)).abs() < 1e-4,
            "estimate-form achieved {achieved} = integrated {integrated_before} \
             + applied {} must be unchanged by the estimator switch",
            outcome.applied_db
        );
        // Independent FIR remeasure of the published buffer: lands
        // at the guarded ceiling, at or under ceiling − guard.
        let published_fir_db = oversampled_true_peak_db_for_test(&normalized, 2);
        assert!(
            published_fir_db <= ceiling - EXPORT_LOUDNESS_GUARD_DB + 0.01,
            "published FIR true peak {published_fir_db} over ceiling − guard {}",
            ceiling - EXPORT_LOUDNESS_GUARD_DB
        );
        assert!(
            (published_fir_db - (ceiling - EXPORT_LOUDNESS_GUARD_DB)).abs() < 0.05,
            "published FIR true peak {published_fir_db} must land at the guarded \
             ceiling {} (cap engaged, not loudness-bound)",
            ceiling - EXPORT_LOUDNESS_GUARD_DB
        );
        let published_true_peak = true_peak_for_export(&normalized, 2, 48_000).unwrap();
        assert!(
            (published_true_peak - published_fir_db).abs() < 0.01,
            "bounce true peak of published buffer {published_true_peak} must \
             match independent FIR {published_fir_db}"
        );
        let after = integrated_lufs_for_export(&normalized, 2, 48_000).unwrap();
        assert!(
            (after - achieved).abs() < 0.1,
            "remeasured {after} vs estimate-form achieved {achieved}"
        );
    }

    #[test]
    fn loudness_normalization_respects_the_atsc_ceiling_at_the_same_target() {
        // Peaky programme normalized to −24 LUFS: the preset table
        // names two ceilings there (ATSC −2, Japanese −1) and the
        // target-only path must honour the stricter one, remeasured
        // as true peak after the gain.
        let mut source = sine_programme(0.05);
        source[2_000] = 0.9;
        source[2_001] = 0.9;
        for (ceiling, normalized) in [
            (
                -2.0,
                prepare_loudness_normalized_export_buffer_with_ceiling(
                    &source, 24, 48_000, 2, -24.0, -2.0, false,
                )
                .unwrap(),
            ),
            (
                -2.0,
                prepare_loudness_normalized_export_buffer(&source, 24, 48_000, 2, -24.0, false)
                    .unwrap(),
            ),
        ] {
            let true_peak_db = true_peak_for_export(&normalized, 2, 48_000).unwrap();
            assert!(
                true_peak_db <= ceiling + 0.01,
                "true peak {true_peak_db} over ATSC ceiling {ceiling}"
            );
        }
    }

    #[test]
    fn loudness_normalization_turns_down_programme_above_zero_lufs() {
        // Float programme hotter than 0 LUFS integrated: the meter
        // range the master preset math admits (≤ +24) turns it down
        // to target instead of falling back to peak normalization.
        let source = sine_programme(1.5);
        let before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        assert!(before > 0.0, "precondition: programme above 0 LUFS, got {before}");
        let normalized =
            prepare_loudness_normalized_export_buffer(&source, 24, 48_000, 2, -23.0, false)
                .unwrap();
        let after = integrated_lufs_for_export(&normalized, 2, 48_000).unwrap();
        assert!(
            (after - (-23.0)).abs() < 0.5,
            "before {before}, after {after}"
        );
    }

    #[test]
    fn wav_file_loudness_helper_lands_on_target_and_refuses_silence_without_rewrite() {
        let unique = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        // Happy path: published PCM24 WAV at a known level takes the
        // gain in place and remeasures on target under the ceiling.
        let path = std::env::temp_dir().join(format!("hirari-lufs-file-{unique}.wav"));
        write_wav_pcm(&path, &sine_programme(0.05), 48_000, 2, 24).unwrap();
        let outcome = normalize_wav_file_loudness(&path, -14.0, -1.0).unwrap();
        assert!(
            outcome.applied_db > 1.0,
            "quiet programme must gain up, got {}",
            outcome.applied_db
        );
        // Reached-target outcome: the full requested delta applied,
        // so no caption may be softened to ceiling-capped or fallback.
        assert!(!outcome.ceiling_capped, "outcome: {outcome:?}");
        assert!(!outcome.peak_normalized_fallback, "outcome: {outcome:?}");
        assert_eq!(outcome.ceiling_dbtp, -1.0);
        let achieved = outcome
            .achieved_lufs
            .expect("measurable programme must report achieved loudness");
        assert!(
            (achieved - (-14.0)).abs() < 0.5,
            "reported achieved {achieved} LUFS"
        );
        let (samples, rate, channels, bits) =
            crate::preview_audio_runtime::decode_audio_channels(&path).unwrap();
        assert_eq!((channels, bits), (2, 24), "rewrite keeps the decoded depth");
        let after = integrated_lufs_for_export(&samples, 2, rate.round() as u32).unwrap();
        assert!(
            (after - (-14.0)).abs() < 0.5,
            "published file landed at {after} LUFS"
        );
        assert!(
            (after - achieved).abs() < 0.5,
            "remeasured {after} vs reported achieved {achieved}"
        );
        let true_peak_db = true_peak_for_export(&samples, 2, rate.round() as u32).unwrap();
        assert!(
            true_peak_db <= -1.0 + 0.01,
            "published true peak {true_peak_db} over ceiling"
        );
        let _ = fs::remove_file(&path);

        // Silence: refused, and the published bytes are untouched so
        // the caller can report or remove the file honestly.
        let silent_path = std::env::temp_dir().join(format!("hirari-lufs-silent-{unique}.wav"));
        write_wav_pcm16(&silent_path, &vec![0.0f32; 96_000], 48_000, 2).unwrap();
        let before = fs::read(&silent_path).unwrap();
        assert_eq!(
            normalize_wav_file_loudness(&silent_path, -14.0, -1.0),
            Err(WavExportError::SilentBuffer)
        );
        assert_eq!(fs::read(&silent_path).unwrap(), before);
        let _ = fs::remove_file(silent_path);
    }

    #[test]
    fn wav_file_loudness_helper_normalizes_wave64_in_place_as_wave64_float() {
        // A WAVE64 bounce (format 3) must take the same in-place
        // loudness settle as a RIFF bounce instead of being refused
        // by the shared RIFF decoder, and must stay WAVE64 float32:
        // the bounded WAVE64 reader re-reading it (rate/channels and
        // landed loudness) is the round-trip proof.
        let unique = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(format!("hirari-lufs-wave64-{unique}.w64"));
        write_wave64_float32(&path, &sine_programme(0.05), 48_000, 2).unwrap();
        let outcome = normalize_wav_file_loudness(&path, -14.0, -1.0).unwrap();
        assert!(
            outcome.applied_db > 1.0,
            "quiet programme must gain up, got {}",
            outcome.applied_db
        );
        assert!(!outcome.ceiling_capped, "outcome: {outcome:?}");
        assert!(!outcome.peak_normalized_fallback, "outcome: {outcome:?}");
        let achieved = outcome
            .achieved_lufs
            .expect("measurable programme must report achieved loudness");
        assert!(
            (achieved - (-14.0)).abs() < 0.5,
            "reported achieved {achieved} LUFS"
        );
        let (rate, channels, samples) = read_wave64_float32(&path).unwrap();
        assert_eq!((rate, channels), (48_000, 2), "rewrite keeps WAVE64 float32");
        let after = integrated_lufs_for_export(&samples, 2, rate).unwrap();
        assert!(
            (after - (-14.0)).abs() < 0.5,
            "published WAVE64 landed at {after} LUFS"
        );
        let _ = fs::remove_file(&path);

        // Silence in WAVE64: refused, and the published bytes are
        // untouched exactly like the RIFF path.
        let silent_path = std::env::temp_dir().join(format!("hirari-lufs-wave64-silent-{unique}.w64"));
        write_wave64_float32(&silent_path, &vec![0.0f32; 96_000], 48_000, 2).unwrap();
        let before = fs::read(&silent_path).unwrap();
        assert_eq!(
            normalize_wav_file_loudness(&silent_path, -14.0, -1.0),
            Err(WavExportError::SilentBuffer)
        );
        assert_eq!(fs::read(&silent_path).unwrap(), before);
        let _ = fs::remove_file(silent_path);
    }

    #[test]
    fn loudness_normalize_outcome_reports_ceiling_capped_achieved_lufs() {
        // Same peaky programme as the ceiling-cap test above: quiet
        // body, one hot peak. The outcome must say the gain was
        // ceiling-capped and must report the achieved loudness the
        // capped gain actually lands on — below the −15 LUFS the
        // remeasured programme admits — never a reached target.
        let mut source = sine_programme(0.05);
        source[2_000] = 0.9;
        source[2_001] = 0.9;
        let before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        let (normalized, outcome) =
            prepare_loudness_normalized_export_buffer_with_ceiling_and_outcome(
                &source, 24, 48_000, 2, -14.0, -1.0, false,
            )
            .unwrap();
        assert!(outcome.ceiling_capped, "outcome: {outcome:?}");
        assert!(!outcome.peak_normalized_fallback, "outcome: {outcome:?}");
        assert_eq!(outcome.ceiling_dbtp, -1.0);
        let achieved = outcome
            .achieved_lufs
            .expect("measurable programme must report achieved loudness");
        assert!(
            achieved < -15.0,
            "ceiling-bound achieved loudness reached target: {achieved}"
        );
        assert!(
            (achieved - (before + outcome.applied_db)).abs() < 1e-4,
            "achieved {achieved} != before {before} + applied {}",
            outcome.applied_db
        );
        let after = integrated_lufs_for_export(&normalized, 2, 48_000).unwrap();
        assert!(
            (after - achieved).abs() < 0.5,
            "remeasured {after} vs reported achieved {achieved}"
        );
    }

    #[test]
    fn loudness_normalize_outcome_reports_unmeasured_peak_fallback() {
        // Short programme (100 ms < one 400 ms gate block): the gated
        // analyzer cannot measure it, so normalization falls back to
        // peak normalization at the ceiling. The outcome must flag
        // that path and report no achieved LUFS at all — a caller
        // captioning this outcome must never claim a LUFS result.
        // Driven through the WAV-file helper, the same entry point
        // the single-WAV bounce caption uses.
        let unique = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(format!("hirari-lufs-short-{unique}.wav"));
        let mut source = Vec::with_capacity(4_800 * 2);
        for frame in 0..4_800usize {
            let sample =
                0.05 * (2.0 * std::f32::consts::PI * 1000.0 * frame as f32 / 48_000.0).sin();
            source.push(sample);
            source.push(sample);
        }
        assert!(
            integrated_lufs_for_export(&source, 2, 48_000).is_none(),
            "precondition: short programme must be unmeasurable"
        );
        write_wav_pcm16(&path, &source, 48_000, 2).unwrap();
        let outcome = normalize_wav_file_loudness(&path, -14.0, -1.0).unwrap();
        assert!(outcome.peak_normalized_fallback, "outcome: {outcome:?}");
        assert_eq!(outcome.achieved_lufs, None, "outcome: {outcome:?}");
        assert!(!outcome.ceiling_capped, "outcome: {outcome:?}");
        assert_eq!(outcome.ceiling_dbtp, -1.0);
        // The oversampled true peak was carried to the guarded
        // ceiling (still no gain clamp on this path): applied gain is
        // ceiling − guard − oversampled peak in dB, up to PCM16
        // quantization of the decoded source programme.
        let source_true_peak_db = oversampled_true_peak_db_for_test(&source, 2);
        let expected_applied_db =
            -1.0 - EXPORT_LOUDNESS_GUARD_DB - source_true_peak_db;
        assert!(
            (outcome.applied_db - expected_applied_db).abs() < 0.1,
            "applied {} vs true-peak-to-guarded-ceiling {}",
            outcome.applied_db,
            expected_applied_db
        );
        let (samples, _rate, _channels, _bits) =
            crate::preview_audio_runtime::decode_audio_channels(&path).unwrap();
        let ceiling_linear = 10f32.powf(-1.0 / 20.0);
        let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
        assert!(
            peak <= ceiling_linear + 1e-4,
            "fallback peak {peak} over ceiling {ceiling_linear}"
        );
        let published_true_peak_db = oversampled_true_peak_db_for_test(&samples, 2);
        assert!(
            published_true_peak_db <= -1.0 + 0.01,
            "fallback true peak {published_true_peak_db} over the −1 dBTP ceiling"
        );
        let _ = fs::remove_file(path);

        // The >2-channel unmeasurable case takes the same flagged
        // fallback through the buffer API.
        let mut four_channel = Vec::with_capacity(48_000 * 4);
        for frame in 0..48_000usize {
            let sample =
                0.05 * (2.0 * std::f32::consts::PI * 1000.0 * frame as f32 / 48_000.0).sin();
            four_channel.extend_from_slice(&[sample, sample, sample, sample]);
        }
        let (prepared, outcome) =
            prepare_loudness_normalized_export_buffer_with_outcome(
                &four_channel, 24, 48_000, 4, -14.0, false,
            )
            .unwrap();
        assert!(outcome.peak_normalized_fallback, "outcome: {outcome:?}");
        assert_eq!(outcome.achieved_lufs, None, "outcome: {outcome:?}");
        assert_eq!(outcome.ceiling_dbtp, -1.0);
        // The multichannel fallback bounds the oversampled peak over
        // every channel, not merely the global sample peak.
        let source_true_peak_db = oversampled_true_peak_db_for_test(&four_channel, 4);
        let expected_applied_db =
            -1.0 - EXPORT_LOUDNESS_GUARD_DB - source_true_peak_db;
        assert!(
            (outcome.applied_db - expected_applied_db).abs() < 0.05,
            "applied {} vs true-peak-to-guarded-ceiling {}",
            outcome.applied_db,
            expected_applied_db
        );
        let published_true_peak_db = oversampled_true_peak_db_for_test(&prepared, 4);
        assert!(
            published_true_peak_db <= -1.0 + 0.01,
            "multichannel fallback true peak {published_true_peak_db} over the −1 dBTP ceiling"
        );
    }

    #[test]
    fn loudness_fallback_bounds_oversampled_true_peak_not_sample_peak() {
        // Short (100 ms, unmeasurable) stereo programme whose samples
        // all sit at ±0.707·A while the waveform peaks at A between
        // samples: 12 kHz at 48 kHz on a 45° phase grid (generated in
        // f64 so the 4-sample period stays exact). Bounding by
        // sample peak — the old fallback — would publish the
        // inter-sample peak over the ceiling by the overshoot
        // margin; bounding by oversampled true peak must land at the
        // guarded ceiling.
        let frames = 4_800usize;
        let mut source = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let sample = (1.4
                * (std::f64::consts::FRAC_PI_4 + std::f64::consts::FRAC_PI_2 * frame as f64)
                    .sin()) as f32;
            source.push(sample);
            source.push(sample);
        }
        let sample_peak_db = 20.0
            * source
                .iter()
                .fold(0.0_f32, |peak, s| peak.max(s.abs()))
                .log10();
        let source_true_peak_db = oversampled_true_peak_db_for_test(&source, 2);
        assert!(
            source_true_peak_db > sample_peak_db + 1.0,
            "precondition: oversampled true peak {source_true_peak_db} must clear \
             sample peak {sample_peak_db} by over 1 dB (sample-peak bounding \
             would overshoot the ceiling by that margin)"
        );
        assert!(
            integrated_lufs_for_export(&source, 2, 48_000).is_none(),
            "precondition: short programme must be unmeasurable"
        );
        let (prepared, outcome) =
            prepare_loudness_normalized_export_buffer_with_outcome(
                &source, 24, 48_000, 2, -14.0, false,
            )
            .unwrap();
        assert!(outcome.peak_normalized_fallback, "outcome: {outcome:?}");
        assert_eq!(outcome.achieved_lufs, None, "outcome: {outcome:?}");
        assert_eq!(outcome.ceiling_dbtp, -1.0);
        let expected_applied_db =
            -1.0 - EXPORT_LOUDNESS_GUARD_DB - source_true_peak_db;
        assert!(
            (outcome.applied_db - expected_applied_db).abs() < 0.05,
            "applied {} vs oversampled-peak-to-guarded-ceiling {}",
            outcome.applied_db,
            expected_applied_db
        );
        let published_true_peak_db = oversampled_true_peak_db_for_test(&prepared, 2);
        assert!(
            published_true_peak_db <= -1.0 + 0.01,
            "fallback published true peak {published_true_peak_db} over the −1 dBTP ceiling"
        );
        assert!(
            (published_true_peak_db - (-1.0 - EXPORT_LOUDNESS_GUARD_DB)).abs() < 0.05,
            "fallback true peak {published_true_peak_db} must land at the guarded ceiling"
        );
    }

    #[test]
    fn measure_only_loudness_outcome_matches_prepare_outcome() {
        // Round-35 P2-2: the poll-thread measure-only recompute must
        // report the prepare path's outcome field-for-field (applied
        // gain, achieved estimate, capped/fallback flags) without
        // materializing the gained copy. Table over the reached,
        // ceiling-capped, short-fallback and multichannel-fallback
        // classes plus the silent refusal.
        // Reached target (turn-down, ceiling not binding).
        let reached_source = sine_programme(0.5);
        let (_, prepared) = prepare_loudness_normalized_export_buffer_with_outcome(
            &reached_source,
            16,
            48_000,
            2,
            -23.0,
            false,
        )
        .unwrap();
        let measured = measure_loudness_normalized_export_outcome(
            &reached_source,
            16,
            48_000,
            2,
            -23.0,
        )
        .unwrap();
        assert_eq!(measured, prepared, "reached outcome must match prepare");
        assert!(!measured.ceiling_capped && !measured.peak_normalized_fallback);

        // Ceiling-capped (quiet body, one hot peak).
        let mut capped_source = sine_programme(0.05);
        capped_source[2_000] = 0.9;
        capped_source[2_001] = 0.9;
        let (_, prepared) = prepare_loudness_normalized_export_buffer_with_outcome(
            &capped_source,
            16,
            48_000,
            2,
            -14.0,
            false,
        )
        .unwrap();
        let measured =
            measure_loudness_normalized_export_outcome(&capped_source, 16, 48_000, 2, -14.0)
                .unwrap();
        assert_eq!(measured, prepared, "capped outcome must match prepare");
        assert!(measured.ceiling_capped, "outcome: {measured:?}");

        // Explicit-ceiling form matches its prepare counterpart too.
        let (_, prepared) =
            prepare_loudness_normalized_export_buffer_with_ceiling_and_outcome(
                &capped_source,
                16,
                48_000,
                2,
                -14.0,
                -2.0,
                false,
            )
            .unwrap();
        let measured =
            measure_loudness_normalized_export_outcome_with_ceiling(
                &capped_source,
                16,
                48_000,
                2,
                -14.0,
                -2.0,
            )
            .unwrap();
        assert_eq!(measured, prepared, "ceiling form must match prepare");
        assert_eq!(measured.ceiling_dbtp, -2.0);

        // Short-programme fallback (< one 400 ms gate block).
        let mut short_source = Vec::with_capacity(4_800 * 2);
        for frame in 0..4_800usize {
            let sample =
                0.05 * (2.0 * std::f32::consts::PI * 1000.0 * frame as f32 / 48_000.0).sin();
            short_source.push(sample);
            short_source.push(sample);
        }
        let (_, prepared) = prepare_loudness_normalized_export_buffer_with_outcome(
            &short_source,
            16,
            48_000,
            2,
            -14.0,
            false,
        )
        .unwrap();
        let measured =
            measure_loudness_normalized_export_outcome(&short_source, 16, 48_000, 2, -14.0)
                .unwrap();
        assert_eq!(measured, prepared, "fallback outcome must match prepare");
        assert!(measured.peak_normalized_fallback && measured.achieved_lufs.is_none());

        // Multichannel fallback (>2 channels are unmeasurable).
        let mut multi_source = Vec::with_capacity(4_800 * 4);
        for frame in 0..4_800usize {
            let sample =
                0.05 * (2.0 * std::f32::consts::PI * 1000.0 * frame as f32 / 48_000.0).sin();
            multi_source.extend_from_slice(&[sample, sample, sample, sample]);
        }
        let (_, prepared) = prepare_loudness_normalized_export_buffer_with_outcome(
            &multi_source,
            16,
            48_000,
            4,
            -14.0,
            false,
        )
        .unwrap();
        let measured =
            measure_loudness_normalized_export_outcome(&multi_source, 16, 48_000, 4, -14.0)
                .unwrap();
        assert_eq!(measured, prepared, "multichannel outcome must match prepare");
        assert!(measured.peak_normalized_fallback);

        // Silent refusal class is identical on both paths.
        let silence = vec![0.0f32; 48_000 * 2];
        assert_eq!(
            measure_loudness_normalized_export_outcome(&silence, 16, 48_000, 2, -14.0),
            Err(WavExportError::SilentBuffer)
        );
        assert_eq!(
            prepare_loudness_normalized_export_buffer_with_outcome(
                &silence,
                16,
                48_000,
                2,
                -14.0,
                false,
            )
            .map(|(_, outcome)| outcome),
            Err(WavExportError::SilentBuffer)
        );
    }
