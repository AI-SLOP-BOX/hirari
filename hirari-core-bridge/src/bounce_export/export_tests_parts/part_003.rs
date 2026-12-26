

    #[test]
    fn single_wav_measured_achieved_matches_remeasure_on_gate_straddle() {
        // Gate-straddle programme (all 1 kHz dual-mono): loud body
        // (2 s), medium body (2 s, 15 LU below), and a long quiet
        // tail (8 s, 48 LU below, its 400 ms blocks just above the
        // −70 LUFS absolute gate). Before the gain the quiet blocks
        // pass the absolute gate and dilute the ungated mean, which
        // drops the relative gate enough for the medium blocks to
        // survive; integrated_before is the loud+medium mean. An
        // 8-sample hot burst (±0.99 pairs, a 12 kHz pattern whose inter-sample
        // peak registers ~+1.9 dBTP) inside the loud body sets the
        // true peak, so the ceiling headroom (~−3 dB) binds against
        // a −1 dB requested delta and the gain turns down ≈3 dB.
        // After that gain the quiet blocks fall below the absolute
        // gate and leave the ungated mean; the relative threshold
        // rises and the medium blocks drop out, so the gated result
        // lands ~3 LU above the integrated+applied estimate. The
        // measured single-WAV outcome must report the remeasured
        // loudness (what the capped caption prints); the legacy
        // estimate form must keep the estimate and miss by the drift.
        // Body level calibrated so the quiet tail's blocks sit just
        // above the −70 LUFS absolute gate (loud block ≈ −21 LUFS,
        // quiet ≈ −69): the ≈−2.1 dB ceiling-bound turn-down below
        // pushes them under it.
        let loud_amp = 0.080_f32;
        let medium_amp = loud_amp * 10f32.powf(-15.0 / 20.0);
        let quiet_amp = loud_amp * 10f32.powf(-48.0 / 20.0);
        let mut source = Vec::with_capacity(576_000 * 2);
        for (amplitude, frames) in [(loud_amp, 96_000usize), (medium_amp, 96_000), (quiet_amp, 384_000)] {
            for frame in 0..frames {
                let sample = amplitude
                    * (2.0 * std::f64::consts::PI * 1000.0 * frame as f64 / 48_000.0).sin()
                        as f32;
                source.push(sample);
                source.push(sample);
            }
        }
        for index in 0..8usize {
            let sample = if (index / 2) % 2 == 0 { 0.99 } else { -0.99 };
            source[(48_000 + index) * 2] = sample;
            source[(48_000 + index) * 2 + 1] = sample;
        }
        let integrated_before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        let true_peak_before = true_peak_for_export(&source, 2, 48_000).unwrap();
        let ceiling = -1.0_f32;
        let headroom_db = ceiling - EXPORT_LOUDNESS_GUARD_DB - true_peak_before;
        let target = integrated_before - 1.0;
        assert!(
            headroom_db < -2.0 && headroom_db > -6.0,
            "precondition: burst-calibrated headroom {headroom_db} (integrated_before \
             {integrated_before}, true_peak_before {true_peak_before}) must bind a \
             ≈3 dB turn-down against the −1 dB requested delta"
        );
        let unique = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let measured_path =
            std::env::temp_dir().join(format!("hirari-lufs-gate-measured-{unique}.wav"));
        let estimate_path =
            std::env::temp_dir().join(format!("hirari-lufs-gate-estimate-{unique}.wav"));
        write_wav_pcm(&measured_path, &source, 48_000, 2, 24).unwrap();
        write_wav_pcm(&estimate_path, &source, 48_000, 2, 24).unwrap();

        let measured = normalize_wav_file_loudness_measured(&measured_path, target, ceiling).unwrap();
        assert!(measured.ceiling_capped, "outcome: {measured:?}");
        assert!(!measured.peak_normalized_fallback, "outcome: {measured:?}");
        assert_eq!(measured.ceiling_dbtp, ceiling);
        assert!(
            (measured.applied_db - headroom_db).abs() < 0.15,
            "applied {} vs ceiling headroom {headroom_db}",
            measured.applied_db
        );
        let achieved = measured
            .achieved_lufs
            .expect("measurable programme must report achieved loudness");
        let estimate = integrated_before + measured.applied_db;
        let (samples, rate, channels, _bits) =
            crate::preview_audio_runtime::decode_audio_channels(&measured_path).unwrap();
        assert_eq!(channels, 2);
        let remeasured =
            integrated_lufs_for_export(&samples, 2, rate.round() as u32).unwrap();
        assert!(
            (achieved - remeasured).abs() < 0.1,
            "measured achieved {achieved} vs remeasured published {remeasured} \
             (estimate {estimate}, integrated_before {integrated_before}, \
             true_peak_before {true_peak_before}, applied {})",
            measured.applied_db
        );
        assert!(
            (achieved - estimate).abs() > 1.0,
            "gate straddle must drift the estimate: achieved {achieved} vs \
             estimate {estimate} (remeasured {remeasured}, integrated_before \
             {integrated_before}, applied {})",
            measured.applied_db
        );
        let true_peak_after =
            true_peak_for_export(&samples, 2, rate.round() as u32).unwrap();
        assert!(
            true_peak_after <= ceiling + 0.01,
            "published true peak {true_peak_after} over ceiling {ceiling}"
        );
        let _ = fs::remove_file(&measured_path);

        // The legacy estimate form on an identical copy keeps
        // reporting integrated+applied and misses the same remeasure
        // by the drift — the two forms differ only in achieved source.
        let legacy = normalize_wav_file_loudness(&estimate_path, target, ceiling).unwrap();
        assert!(legacy.ceiling_capped, "outcome: {legacy:?}");
        let legacy_achieved = legacy
            .achieved_lufs
            .expect("measurable programme must report achieved loudness");
        assert!(
            (legacy_achieved - (integrated_before + legacy.applied_db)).abs() < 0.1,
            "legacy achieved {legacy_achieved} must stay the integrated+applied \
             estimate (integrated_before {integrated_before}, applied {})",
            legacy.applied_db
        );
        let (legacy_samples, legacy_rate, _channels, _bits) =
            crate::preview_audio_runtime::decode_audio_channels(&estimate_path).unwrap();
        let legacy_remeasured =
            integrated_lufs_for_export(&legacy_samples, 2, legacy_rate.round() as u32).unwrap();
        assert!(
            (legacy_achieved - legacy_remeasured).abs() > 1.0,
            "legacy estimate {legacy_achieved} must miss the remeasure \
             {legacy_remeasured} by the gate-straddle drift"
        );
        let _ = fs::remove_file(&estimate_path);

        // Silence refusal is unchanged on the measured form: refused
        // before any remeasure, and the published bytes are untouched.
        let silent_path =
            std::env::temp_dir().join(format!("hirari-lufs-gate-silent-{unique}.wav"));
        write_wav_pcm16(&silent_path, &vec![0.0f32; 96_000], 48_000, 2).unwrap();
        let silent_before = fs::read(&silent_path).unwrap();
        assert_eq!(
            normalize_wav_file_loudness_measured(&silent_path, target, ceiling),
            Err(WavExportError::SilentBuffer)
        );
        assert_eq!(fs::read(&silent_path).unwrap(), silent_before);
        let _ = fs::remove_file(silent_path);
    }

    #[test]
    fn orchestrator_normalizes_jobs_to_their_lufs_target() {
        let directory = std::env::temp_dir().join(format!(
            "hirari-lufs-batch-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&directory).unwrap();
        let frames = 96_000usize;
        let mut source = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let sample =
                0.5 * (2.0 * std::f32::consts::PI * 1000.0 * frame as f32 / 48_000.0).sin();
            source.push(sample);
            source.push(sample);
        }
        let mut orchestrator = ExportOrchestrator::new();
        orchestrator.add_job(ExportJob {
            name: "Broadcast Master".into(),
            codec: Codec::WAV,
            bit_depth: 24,
            sample_rate: 48_000,
            normalize: true,
            lufs_target: -23.0,
            bitrate_kbps: 0,
        });
        let paths = orchestrator
            .execute_jobs_with_buffers(&directory, &[source], 2)
            .unwrap();
        assert_eq!(paths.len(), 1);
        let bytes = fs::read(&paths[0]).unwrap();
        assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 24);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn stem_export_writes_each_atomic_output_with_requested_depth() {
        let directory = std::env::temp_dir().join(format!(
            "hirari-stems-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&directory).unwrap();
        let paths = export_stems_to_wav(
            &directory,
            &[
                ("Drums".into(), vec![0.2, -0.2]),
                ("Bass Bus".into(), vec![0.4, -0.4]),
            ],
            48_000,
            1,
            24,
            true,
            true,
        )
        .unwrap();
        assert_eq!(paths.len(), 2);
        for path in paths {
            let bytes = fs::read(&path).unwrap();
            assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 24);
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir(directory);
    }

    #[test]
    fn aiff_writer_emits_big_endian_pcm16_and_atomic_output() {
        let path =
            std::env::temp_dir().join(format!("hirari-aiff-{}-{}.aiff", std::process::id(), 1));
        let _ = fs::remove_file(&path);
        write_aiff_pcm16(&path, &[1.0, -1.0], 44_100, 1).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"FORM");
        assert_eq!(&bytes[8..12], b"AIFF");
        assert_eq!(&bytes[12..16], b"COMM");
        let ssnd = bytes.windows(4).position(|chunk| chunk == b"SSND").unwrap();
        let data = ssnd + 16;
        assert_eq!(&bytes[data..data + 2], &[0x7f, 0xff]);
        assert_eq!(&bytes[data + 2..data + 4], &[0x80, 0x01]);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn orchestrator_exports_aiff_jobs_with_aiff_extension() {
        let directory =
            std::env::temp_dir().join(format!("hirari-aiff-batch-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let mut orchestrator = ExportOrchestrator::new();
        orchestrator.add_job(ExportJob {
            name: "Vocal Mix".into(),
            codec: Codec::AIFF,
            bit_depth: 16,
            sample_rate: 44_100,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 0,
        });
        let paths = orchestrator
            .execute_jobs_with_buffers(&directory, &[vec![0.0, 0.25, -0.25, 0.0]], 1)
            .unwrap();
        assert_eq!(paths.len(), 1);
        assert_eq!(
            paths[0].extension().and_then(|value| value.to_str()),
            Some("aiff")
        );
        assert_eq!(&fs::read(&paths[0]).unwrap()[0..4], b"FORM");
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn flac_export_publishes_only_after_ffmpeg_succeeds() {
        let path = std::env::temp_dir().join(format!("hirari-flac-{}.flac", std::process::id()));
        let _ = fs::remove_file(&path);
        let samples = vec![0.0_f32; 4096];
        export_interleaved_buffer_to_flac(&path, &samples, 44_100, 1, true).unwrap();
        assert_eq!(&fs::read(&path).unwrap()[0..4], b"fLaC");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn orchestrator_exports_flac_jobs_when_ffmpeg_is_available() {
        let directory =
            std::env::temp_dir().join(format!("hirari-flac-batch-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let mut orchestrator = ExportOrchestrator::new();
        orchestrator.add_job(ExportJob {
            name: "Master Mix".into(),
            codec: Codec::FLAC,
            bit_depth: 16,
            sample_rate: 44_100,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 0,
        });
        let paths = orchestrator
            .execute_jobs_with_buffers(&directory, &[vec![0.0_f32; 4096]], 1)
            .unwrap();
        assert_eq!(
            paths[0].extension().and_then(|value| value.to_str()),
            Some("flac")
        );
        assert_eq!(&fs::read(&paths[0]).unwrap()[0..4], b"fLaC");
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn orchestrator_exports_mp3_and_aac_jobs_when_ffmpeg_is_available() {
        if std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_err()
        {
            return;
        }
        let directory =
            std::env::temp_dir().join(format!("hirari-lossy-batch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        let samples: Vec<f32> = (0..4_800)
            .flat_map(|index| {
                let value = ((index as f32 / 48_000.0) * 440.0 * std::f32::consts::TAU).sin() * 0.1;
                [value, value]
            })
            .collect();
        let mut orchestrator = ExportOrchestrator::new();
        orchestrator.add_job(ExportJob {
            name: "Mp3 Mix".into(),
            codec: Codec::MP3,
            bit_depth: 16,
            sample_rate: 48_000,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 320,
        });
        orchestrator.add_job(ExportJob {
            name: "Aac Mix".into(),
            codec: Codec::AAC,
            bit_depth: 16,
            sample_rate: 48_000,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 256,
        });
        let paths = orchestrator
            .execute_jobs_with_buffers(&directory, &[samples.clone(), samples], 2)
            .unwrap();
        assert_eq!(paths.len(), 2);
        assert_eq!(
            paths[0].extension().and_then(|value| value.to_str()),
            Some("mp3")
        );
        assert_eq!(
            paths[1].extension().and_then(|value| value.to_str()),
            Some("m4a")
        );
        assert!(fs::metadata(&paths[0]).unwrap().len() > 100);
        let aac_bytes = fs::read(&paths[1]).unwrap();
        assert_eq!(&aac_bytes[4..8], b"ftyp");
        let _ = fs::remove_dir_all(directory);
    }
