

    #[test]
    fn processing_chain_pitch_shift_moves_a_sine_by_octaves() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-pitch");
        let frames: u32 = 24_000;
        let (track, region) = seed_region(&core, &directory, frames, |frame| {
            let sine = (frame as f32 / 48_000.0 * 440.0 * std::f32::consts::TAU).sin();
            (sine * 0.5 * 32_767.0) as i16
        });
        let before = read_region_samples(&core, track, region, frames);
        assert!(peak(&before) > 0.4, "seed sine must carry signal");
        let frequency_of = |samples: &[f32]| -> f32 {
            let mut previous = 0.0f32;
            let mut crossings = 0u32;
            for sample in samples {
                if previous <= 0.0 && *sample > 0.0 {
                    crossings += 1;
                }
                previous = *sample;
            }
            crossings as f32 * 48_000.0 / samples.len() as f32
        };
        let seed_hz = frequency_of(&before);
        assert!((seed_hz - 440.0).abs() < 10.0, "seed {seed_hz} Hz");

        // +12 semitones moves 440 Hz to ~880 Hz in place.
        assert!(core.append_region_processing(track, region, 1, "pitch_shift", 12.0, true));
        assert!(core.apply_region_processing_chain(track, region));
        let octave_up = read_region_samples(&core, track, region, frames);
        assert_eq!(octave_up.len(), frames as usize);
        assert!(octave_up.iter().all(|sample| sample.is_finite()));
        assert!(peak(&octave_up) > 0.2, "shifted sine must carry signal");
        let up_hz = frequency_of(&octave_up);
        assert!((up_hz - 880.0).abs() < 15.0, "octave up {up_hz} Hz");

        // Undo restores the source and the applied step; clearing the
        // restored history lets -12 semitones move it to ~220 Hz alone.
        core.undo();
        let restored = read_region_samples(&core, track, region, frames);
        assert_eq!(restored, before);
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON after undo");
        assert_eq!(history["steps"].as_array().expect("steps").len(), 1);
        assert_eq!(history["steps"][0]["operation"], "pitch_shift");
        assert!(core.clear_region_processing(track, region));
        assert!(core.append_region_processing(track, region, 2, "pitch_shift", -12.0, true));
        assert!(core.apply_region_processing_chain(track, region));
        let octave_down = read_region_samples(&core, track, region, frames);
        let down_hz = frequency_of(&octave_down);
        assert!((down_hz - 220.0).abs() < 12.0, "octave down {down_hz} Hz");

        // Out-of-range pitch is refused before the audio is touched.
        let kept = read_region_samples(&core, track, region, frames);
        assert!(core.append_region_processing(track, region, 3, "pitch_shift", 30.0, true));
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "invalid_pitch_semitones");
        let after_refusal = read_region_samples(&core, track, region, frames);
        assert_eq!(after_refusal, kept);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_formant_preserving_pitch_shift_keeps_octaves() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-pitch-formant");
        let frames: u32 = 24_000;
        let (track, region) = seed_region(&core, &directory, frames, |frame| {
            let sine = (frame as f32 / 48_000.0 * 440.0 * std::f32::consts::TAU).sin();
            (sine * 0.5 * 32_767.0) as i16
        });
        let before = read_region_samples(&core, track, region, frames);
        let frequency_of = |samples: &[f32]| -> f32 {
            let mut previous = 0.0f32;
            let mut crossings = 0u32;
            for sample in samples {
                if previous <= 0.0 && *sample > 0.0 {
                    crossings += 1;
                }
                previous = *sample;
            }
            crossings as f32 * 48_000.0 / samples.len() as f32
        };

        assert!(core.append_region_processing(track, region, 1, "pitch_shift_formant", 12.0, true));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["applied"], 1);
        let octave_up = read_region_samples(&core, track, region, frames);
        assert!(octave_up.iter().all(|sample| sample.is_finite()));
        assert!(peak(&octave_up) > 0.2, "formant shift must carry signal");
        let up_hz = frequency_of(&octave_up);
        assert!((up_hz - 880.0).abs() < 15.0, "formant octave up {up_hz} Hz");

        // Undo brings back the source and the formant step; clear then
        // shift an octave down with formants preserved.
        core.undo();
        assert_eq!(read_region_samples(&core, track, region, frames), before);
        assert!(core.clear_region_processing(track, region));
        assert!(core.append_region_processing(
            track,
            region,
            2,
            "pitch_shift_formant",
            -12.0,
            true
        ));
        assert!(core.apply_region_processing_chain(track, region));
        let octave_down = read_region_samples(&core, track, region, frames);
        assert!(octave_down.iter().all(|sample| sample.is_finite()));
        assert!(peak(&octave_down) > 0.2, "formant shift must carry signal");
        let down_hz = frequency_of(&octave_down);
        assert!(
            (down_hz - 220.0).abs() < 12.0,
            "formant octave down {down_hz} Hz"
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_formant_shift_changes_the_harmonic_balance() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-formant");
        let frames: u32 = 24_000;
        let (track, region) = seed_region(&core, &directory, frames, |frame| {
            let seconds = frame as f32 / 48_000.0;
            let mut sample = 0.0f32;
            for harmonic in 1..=8 {
                let phase = std::f32::consts::TAU * 220.0 * harmonic as f32 * seconds;
                sample += phase.sin() / harmonic as f32;
            }
            (sample * 0.08 * 32_767.0) as i16
        });
        let before = read_region_samples(&core, track, region, frames);
        let frequency_of = |samples: &[f32]| -> f32 {
            let mut previous = 0.0f32;
            let mut crossings = 0u32;
            for sample in samples {
                if previous <= 0.0 && *sample > 0.0 {
                    crossings += 1;
                }
                previous = *sample;
            }
            crossings as f32 * 48_000.0 / samples.len() as f32
        };
        assert!((frequency_of(&before) - 220.0).abs() < 10.0);

        assert!(core.append_region_processing(track, region, 1, "formant_shift", 12.0, true));
        assert!(core.apply_region_processing_chain(track, region));
        let after = read_region_samples(&core, track, region, frames);
        assert_eq!(after.len(), frames as usize);
        assert!(after.iter().all(|sample| sample.is_finite()));
        assert!(peak(&after) > 0.05, "formant shift must carry signal");
        // Shifting the formant up brightens the harmonic stack: the
        // zero-crossing rate rises from the 220 Hz fundamental rate even
        // though no transposition was requested.
        let brightened = frequency_of(&after);
        assert!(
            brightened > 300.0,
            "formant shift up must brighten the stack, got {brightened} Hz"
        );
        // ...while the spectral envelope move changes the waveform.
        let changed = before
            .iter()
            .zip(&after)
            .filter(|(left, right)| (*left - *right).abs() > 0.005)
            .count();
        assert!(
            changed > frames as usize / 4,
            "formant shift must reshape the waveform ({changed} samples changed)"
        );

        // Out-of-range formant is refused before the audio is touched.
        let kept = after.clone();
        assert!(core.append_region_processing(track, region, 2, "formant_shift", 30.0, true));
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "invalid_formant_semitones");
        assert_eq!(read_region_samples(&core, track, region, frames), kept);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_fades_shape_the_edges_without_touching_the_body() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-fades");
        let frames = 24_000u32;
        let (track, region) = seed_region(&core, &directory, frames, |_| 16_384);
        let before = read_region_samples(&core, track, region, frames);

        assert!(core.append_region_processing(track, region, 1, "fade_in", 0.01, true));
        assert!(core.apply_region_processing_chain(track, region));
        let faded_in = read_region_samples(&core, track, region, frames);
        assert_eq!(faded_in.len(), frames as usize);
        assert!(faded_in.iter().all(|sample| sample.is_finite()));
        assert!(faded_in[0].abs() < 0.01, "first {}", faded_in[0]);
        assert!((faded_in[240] - 0.25).abs() < 0.02, "mid {}", faded_in[240]);
        assert!((faded_in[480] - 0.5).abs() < 0.01, "end {}", faded_in[480]);
        assert!(
            (faded_in[12_000] - 0.5).abs() < 0.01,
            "body {}",
            faded_in[12_000]
        );
        assert_eq!(
            &faded_in[481..],
            &before[481..],
            "fade-in must keep the body"
        );

        // Undo restores the source; then fade-out mirrors over the tail.
        core.undo();
        assert_eq!(read_region_samples(&core, track, region, frames), before);
        assert!(core.clear_region_processing(track, region));
        assert!(core.append_region_processing(track, region, 2, "fade_out", 0.01, true));
        assert!(core.apply_region_processing_chain(track, region));
        let faded_out = read_region_samples(&core, track, region, frames);
        assert!(faded_out[frames as usize - 1].abs() < 0.01);
        assert!((faded_out[frames as usize - 241] - 0.25).abs() < 0.02);
        assert!((faded_out[0] - 0.5).abs() < 0.01);
        assert_eq!(
            &faded_out[..frames as usize - 481],
            &before[..frames as usize - 481]
        );

        // A fade longer than ten seconds is refused before the audio is touched.
        assert!(core.append_region_processing(track, region, 3, "fade_in", 11.0, true));
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "invalid_fade_seconds");
        assert_eq!(read_region_samples(&core, track, region, frames), faded_out);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn dop_preview_auditions_chain_and_source_without_mutating_region() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-preview");
        let frames = 12_000u32;
        let (track, region) = seed_region(&core, &directory, frames, |frame| {
            let sine = (frame as f32 / 48_000.0 * 220.0 * std::f32::consts::TAU).sin();
            (sine * 0.4 * 32_767.0) as i16
        });
        let before = read_region_samples(&core, track, region, frames);
        assert!(core.append_region_processing(track, region, 1, "reverse", 0.0, true));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.preview_region_processing_chain_diagnostic_json(track, region))
                .expect("preview diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "preview_region_processing_chain");
        assert_eq!(diagnostic["applied"], 1);
        assert_eq!(diagnostic["changed"], true);
        // Auditioning never applies the chain or mutates audio/history.
        assert_eq!(read_region_samples(&core, track, region, frames), before);
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        assert_eq!(history["steps"].as_array().map_or(0, Vec::len), 1);
        assert!(core.preview_region_processing_chain(track, region));
        assert_eq!(read_region_samples(&core, track, region, frames), before);
        // Dry preview renders the source and also leaves the chain intact.
        let dry: serde_json::Value =
            serde_json::from_str(&core.preview_region_source_diagnostic_json(track, region))
                .expect("dry preview JSON");
        assert_eq!(dry["ok"], true);
        assert_eq!(dry["operation"], "preview_region_source");
        assert_eq!(read_region_samples(&core, track, region, frames), before);
        // Refusals mirror the apply path: an empty chain cannot audition.
        assert!(core.clear_region_processing(track, region));
        let missing: serde_json::Value =
            serde_json::from_str(&core.preview_region_processing_chain_diagnostic_json(track, region))
                .expect("empty chain preview JSON");
        assert_eq!(missing["ok"], false);
        assert_eq!(missing["code"], "no_enabled_processing_steps");
        assert!(core.preview_region_source(track, region));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_phase_invert_and_channel_swap_ops() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-phase-swap");
        let frames: u32 = 4_800;
        let (track, region) = seed_region(&core, &directory, frames, |frame| {
            if frame % 2 == 0 { 8192 } else { -8192 }
        });
        let before = read_region_samples(&core, track, region, frames);
        // Invert phase flips every sample's polarity, undo restores.
        assert!(core.append_region_processing(track, region, 1, "invert_phase", 0.0, true));
        assert!(core.apply_region_processing_chain(track, region));
        let inverted = read_region_samples(&core, track, region, frames);
        assert_eq!(inverted.len(), before.len());
        for (a, b) in before.iter().zip(&inverted) {
            assert!((*a + *b).abs() < 1.0e-5, "polarity flipped: {a} vs {b}");
        }
        core.undo();
        assert_eq!(read_region_samples(&core, track, region, frames), before);

        // Swap channels only changes stereo (left/right exchange).
        assert!(core.clear_region_processing(track, region));
        assert!(core.append_region_processing(track, region, 2, "swap_channels", 0.0, true));
        // Mono swap is a no-op (no enabled change, apply reports success without edit).
        assert!(core.apply_region_processing_chain(track, region));
        let after_mono = read_region_samples(&core, track, region, frames);
        assert_eq!(after_mono, before, "mono channels cannot swap");

        // Stereo fixture for swap verification.
        let stereo_wav = directory.join("stereo.wav");
        let stereo_frames: u32 = 1_024;
        let mut samples = Vec::with_capacity(stereo_frames as usize * 2);
        for frame in 0..stereo_frames {
            let left = if frame % 64 < 32 { 0.5f32 } else { -0.25 };
            let right = -left * 0.5;
            samples.push(left);
            samples.push(right);
        }
        hirari_core_bridge_export_write(&stereo_wav, &samples);
        let stereo_track = core.add_audio_track();
        assert!(core.add_region(stereo_track, &stereo_wav.to_string_lossy(), 0.0));
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let stereo_region = layout
            .as_array()
            .and_then(|tracks| {
                tracks
                    .iter()
                    .find(|t| t["id"].as_u64() == Some(u64::from(stereo_track)))
            })
            .and_then(|t| t["regions"].as_array())
            .and_then(|regions| regions.first())
            .and_then(|region| region["id"].as_u64())
            .expect("stereo region id") as u32;
        assert!(core.append_region_processing(
            stereo_track,
            stereo_region,
            1,
            "swap_channels",
            0.0,
            true
        ));
        assert!(core.apply_region_processing_chain(stereo_track, stereo_region));
        let mut expected = Vec::new();
        for frame in 0..stereo_frames as usize {
            expected.push(samples[frame * 2 + 1]);
            expected.push(samples[frame * 2]);
        }
        let swapped_lr = read_stereo_region_samples(&core, stereo_track, stereo_region, stereo_frames);
        assert_eq!(swapped_lr.len(), expected.len());
        for (a, b) in swapped_lr.iter().zip(&expected) {
            assert!((*a - *b).abs() < 1.0e-4, "swapped {a} vs {b}");
        }
        let _ = std::fs::remove_dir_all(&directory);
    }

    fn hirari_core_bridge_export_write(path: &std::path::Path, samples: &[f32]) {
        assert!(crate::export::write_wav_pcm16(path, samples, 48_000, 2).is_ok());
    }

    fn read_stereo_region_samples(
        core: &HirariCore,
        track: u32,
        region: u32,
        frames: u32,
    ) -> Vec<f32> {
        let response = core.ara2_read_region_audio_json(track, region, 0, frames, 2);
        let value: serde_json::Value =
            serde_json::from_str(&response).expect("ara2 stereo read response");
        value["samples"]
            .as_array()
            .expect("ara2 samples must be an array")
            .iter()
            .map(|sample| sample.as_f64().unwrap_or(f64::NAN) as f32)
            .collect()
    }
