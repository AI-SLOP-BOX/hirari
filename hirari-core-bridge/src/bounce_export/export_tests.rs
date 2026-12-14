// Export writer and format contract tests.

use super::*;
mod tests {
    use super::*;

    #[test]
    fn freeze_audio_detailed_distinguishes_completed_and_before_rename() {
        // Round-35 P3: completed streams report Completed; a cancel
        // before finish reports FailedBeforeRename and leaves a
        // pre-existing output byte-identical (the writer's temp is
        // cleaned, its rename never happens). FailedAfterRename
        // (post-rename dir-sync failure) has no fault-injection seam
        // for the parent-dir sync, so it is pinned by construction
        // (consumed temp detection in finish_with_policy) only.
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let path = std::env::temp_dir().join(format!(
            "hirari-freeze-audio-outcome-{}-{stamp}.wav",
            std::process::id()
        ));
        let left = vec![0.25f32; 8192];
        let right = vec![-0.25f32; 8192];

        // Cancel on the first keep_writing call: before any rename.
        std::fs::write(&path, b"previous-complete-freeze").unwrap();
        assert_eq!(
            write_freeze_audio_detailed(&path, 48_000, &left, &right, |_| false),
            FreezeAudioWrite::FailedBeforeRename
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"previous-complete-freeze",
            "a before-rename failure must preserve the pre-existing file"
        );
        assert!(
            !write_freeze_audio(&path, 48_000, &left, &right, |_| false),
            "legacy bool form reports the cancelled stream as false"
        );

        // Full run completes and replaces the file; the bool legacy
        // form agrees.
        assert_eq!(
            write_freeze_audio_detailed(&path, 48_000, &left, &right, |_| true),
            FreezeAudioWrite::Completed
        );
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert!(write_freeze_audio(&path, 48_000, &left, &right, |_| true));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn writes_valid_pcm16_wav_atomically() {
        let path = std::env::temp_dir().join(format!("hirari-export-{}.wav", std::process::id()));
        write_wav_pcm16(&path, &[0.0, 0.5, -0.5, 1.0], 48_000, 2).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(bytes.len(), 52);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn writes_valid_wave64_float_with_64_bit_chunk_sizes() {
        let path = std::env::temp_dir().join(format!("hirari-export-{}.w64", std::process::id()));
        write_wave64_float32(&path, &[0.0, 0.5, -0.5, 1.0], 48_000, 2).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[24..28], b"WAVE");
        assert_eq!(
            u64::from_le_bytes(bytes[16..24].try_into().unwrap()),
            bytes.len() as u64
        );
        assert_eq!(&bytes[40..44], b"fmt ");
        assert_eq!(&bytes[80..84], b"data");
        assert_eq!(u64::from_le_bytes(bytes[96..104].try_into().unwrap()), 40);
        assert_eq!(bytes.len(), 120);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn wave64_float_writer_round_trips_through_reader() {
        let path = std::env::temp_dir().join(format!(
            "hirari-export-roundtrip-{}.w64",
            std::process::id()
        ));
        let source = vec![0.0, 0.5, -0.5, 1.0];
        write_wave64_float32(&path, &source, 96_000, 2).unwrap();
        let (rate, channels, decoded) = read_wave64_float32(&path).unwrap();
        assert_eq!(rate, 96_000);
        assert_eq!(channels, 2);
        assert_eq!(decoded, source);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn wave64_reader_rejects_oversized_files_before_loading() {
        let path = std::env::temp_dir().join(format!(
            "hirari-export-oversized-{}.w64",
            std::process::id()
        ));
        let file = fs::File::create(&path).unwrap();
        file.set_len(513 * 1024 * 1024 + 1).unwrap();
        assert_eq!(
            read_wave64_float32(&path),
            Err(WavExportError::FileTooLarge)
        );
        let _ = fs::remove_file(path);
    }

    #[test]
    fn writes_pcm24_and_pcm32_headers_and_payloads() {
        for bit_depth in [24, 32] {
            let path = std::env::temp_dir().join(format!(
                "hirari-export-{}-{}.wav",
                std::process::id(),
                bit_depth
            ));
            write_wav_pcm(&path, &[0.0, 0.5, -0.5, 1.0], 48_000, 2, bit_depth).unwrap();
            let bytes = fs::read(&path).unwrap();
            assert_eq!(&bytes[0..4], b"RIFF");
            assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), bit_depth as u16);
            assert_eq!(bytes.len(), 44 + 4 * (bit_depth as usize / 8));
            let _ = fs::remove_file(path);
        }
    }

    #[test]
    fn preserves_interleaved_channel_order_for_multichannel_export() {
        let path = std::env::temp_dir().join(format!(
            "hirari-export-multichannel-{}-{}.wav",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));
        // Two frames in explicit L/R/C order. The payload must remain
        // interleaved in that order rather than being silently downmixed.
        write_wav_pcm16(&path, &[0.25, -0.25, 0.5, -0.5, 0.75, -0.75], 48_000, 3).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 3);
        assert_eq!(u16::from_le_bytes([bytes[32], bytes[33]]), 6);
        let payload = &bytes[44..];
        let samples: Vec<i16> = payload
            .chunks_exact(2)
            .map(|chunk| i16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        assert_eq!(samples, vec![8192, -8192, 16384, -16384, 24575, -24575]);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn rejects_invalid_export_input() {
        let path = std::env::temp_dir().join("hirari-invalid-export.wav");
        assert_eq!(
            write_wav_pcm16(&path, &[0.0, f32::NAN], 48_000, 1),
            Err(WavExportError::NonFiniteSample)
        );
        assert_eq!(
            write_wav_pcm16(&path, &[0.0], 48_000, 2),
            Err(WavExportError::IncompleteFrame)
        );
        assert_eq!(
            write_wav_pcm16(&path, &[], 48_000, 2),
            Err(WavExportError::EmptyBuffer)
        );
        assert_eq!(
            export_interleaved_buffer_to_wav(&path, &[0.0, 0.0], 48_000, 2, false),
            Err(WavExportError::RendererNotConnected)
        );
        assert_eq!(
            export_interleaved_buffer_to_wave64(&path, &[0.0, 0.0], 48_000, 2, false),
            Err(WavExportError::RendererNotConnected)
        );
    }

    #[test]
    fn supports_unicode_path_and_rejects_empty_or_corrupt_wav() {
        let dir = std::env::temp_dir().join(format!("hirari-音声-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("テイク-96k.wav");
        write_wav_pcm(&path, &[0.0, 0.25, -0.25, 0.5], 96_000, 2, 32).unwrap();
        assert!(path.is_file());
        assert!(read_wave64_float32(&path).is_err());
        let empty = dir.join("empty.wav");
        fs::write(&empty, []).unwrap();
        assert!(read_wave64_float32(&empty).is_err());
        let corrupt = dir.join("corrupt.wav");
        fs::write(&corrupt, b"not-a-wave").unwrap();
        assert!(read_wave64_float32(&corrupt).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn exports_multiple_sample_rates_without_cross_contamination() {
        let root = std::env::temp_dir().join(format!("hirari-rates-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let rates = [44_100_u32, 48_000, 96_000];
        let mut paths = Vec::new();
        for rate in rates {
            let path = root.join(format!("{rate}.wav"));
            write_wav_pcm(&path, &[0.0, 0.25, -0.25, 0.5], rate, 1, 24).unwrap();
            paths.push(path);
        }
        for (path, rate) in paths.iter().zip(rates) {
            let bytes = fs::read(path).unwrap();
            let stored = u32::from_le_bytes(bytes[24..28].try_into().unwrap());
            assert_eq!(stored, rate);
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn low_level_writers_share_the_same_sample_rate_floor() {
        let path =
            std::env::temp_dir().join(format!("hirari-invalid-rate-{}.wav", std::process::id()));
        assert_eq!(
            write_wav_pcm(&path, &[0.0, 0.0], 1, 1, 16),
            Err(WavExportError::InvalidSampleRate)
        );
        assert_eq!(
            write_wav_float32(&path, &[0.0, 0.0], 1, 1),
            Err(WavExportError::InvalidSampleRate)
        );
        let _ = fs::remove_file(path);
    }

    #[test]
    fn orchestrator_exposes_explicit_wave64_export() {
        let path = std::env::temp_dir().join(format!(
            "hirari-wave64-orchestrator-{}.w64",
            std::process::id()
        ));
        let mut orchestrator = ExportOrchestrator::new();
        orchestrator
            .export_interleaved_buffer_to_wave64(&path, &[0.0, 0.25], 48_000, 2, true)
            .unwrap();
        let (_, channels, samples) = read_wave64_float32(&path).unwrap();
        assert_eq!(channels, 2);
        assert_eq!(samples, vec![0.0, 0.25]);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn orchestrator_exports_connected_interleaved_buffer() {
        let path = std::env::temp_dir().join(format!(
            "hirari-orchestrated-export-{}-{}.wav",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));
        let mut orchestrator = ExportOrchestrator::new();
        assert!(orchestrator
            .export_interleaved_buffer_to_wav(&path, &[0.0, 0.25], 48_000, 2, true)
            .is_ok());
        assert!(orchestrator.last_error.is_none());
        assert_eq!(&fs::read(&path).unwrap()[0..4], b"RIFF");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn orchestrator_keeps_pcm_and_float_encoding_explicit() {
        let root =
            std::env::temp_dir().join(format!("hirari-orchestrated-format-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let mut orchestrator = ExportOrchestrator::new();
        let pcm = root.join("pcm24.wav");
        let float = root.join("float32.wav");
        assert!(orchestrator
            .export_interleaved_buffer_to_wav_with_format(
                &pcm,
                &[0.25, -0.25],
                48_000,
                1,
                24,
                false,
                true,
            )
            .is_ok());
        assert!(orchestrator
            .export_interleaved_buffer_to_wav_with_format(
                &float,
                &[0.25, -0.25],
                48_000,
                1,
                32,
                true,
                true,
            )
            .is_ok());
        let pcm_bytes = fs::read(&pcm).unwrap();
        let float_bytes = fs::read(&float).unwrap();
        assert_eq!(u16::from_le_bytes([pcm_bytes[20], pcm_bytes[21]]), 1);
        assert_eq!(u16::from_le_bytes([pcm_bytes[34], pcm_bytes[35]]), 24);
        assert_eq!(u16::from_le_bytes([float_bytes[20], float_bytes[21]]), 3);
        assert_eq!(u16::from_le_bytes([float_bytes[34], float_bytes[35]]), 32);
        assert_eq!(
            orchestrator.export_interleaved_buffer_to_wav_with_format(
                &root.join("invalid.wav"),
                &[0.0],
                48_000,
                1,
                24,
                true,
                true,
            ),
            Err(WavExportError::UnsupportedFormat)
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn accepts_bit_depths_supported_by_connected_writer() {
        let mut orchestrator = ExportOrchestrator::new();
        orchestrator.add_job(ExportJob {
            name: "24-bit delivery".into(),
            codec: Codec::WAV,
            bit_depth: 24,
            sample_rate: 48_000,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 0,
        });
        assert_eq!(orchestrator.jobs.len(), 1);
        assert!(orchestrator.last_error.is_none());
    }

    #[test]
    fn rejects_export_jobs_below_audio_sample_rate_floor() {
        let mut orchestrator = ExportOrchestrator::new();
        orchestrator.add_job(ExportJob {
            name: "invalid-rate".into(),
            codec: Codec::WAV,
            bit_depth: 16,
            sample_rate: 1,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 0,
        });
        assert!(orchestrator.jobs.is_empty());
        assert_eq!(
            orchestrator.last_error.as_deref(),
            Some("invalid export job")
        );
        assert!(!orchestrator.audit_export());
    }

    #[test]
    fn rejects_queue_codecs_and_depths_without_connected_writers() {
        let mut orchestrator = ExportOrchestrator::new();
        // MP3 without an in-range bitrate (0 = unset) is rejected at
        // enqueue rather than failing asynchronously after queuing.
        orchestrator.add_job(ExportJob {
            name: "lossy-in-queue".into(),
            codec: Codec::MP3,
            bit_depth: 16,
            sample_rate: 48_000,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 0,
        });
        orchestrator.add_job(ExportJob {
            name: "wide-aiff".into(),
            codec: Codec::AIFF,
            bit_depth: 24,
            sample_rate: 48_000,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 0,
        });
        orchestrator.add_job(ExportJob {
            name: "wide-flac".into(),
            codec: Codec::FLAC,
            bit_depth: 24,
            sample_rate: 48_000,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 0,
        });
        assert!(orchestrator.jobs.is_empty());
        assert_eq!(
            orchestrator.last_error.as_deref(),
            Some("invalid export job")
        );
    }

    #[test]
    fn accepts_lossy_queue_jobs_with_valid_bitrates() {
        let mut orchestrator = ExportOrchestrator::new();
        orchestrator.add_job(ExportJob {
            name: "mp3-in-queue".into(),
            codec: Codec::MP3,
            bit_depth: 16,
            sample_rate: 48_000,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 320,
        });
        orchestrator.add_job(ExportJob {
            name: "aac-in-queue".into(),
            codec: Codec::AAC,
            bit_depth: 16,
            sample_rate: 48_000,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 256,
        });
        // 127 kbps is not an MP3-valid rate.
        orchestrator.add_job(ExportJob {
            name: "mp3-bad-bitrate".into(),
            codec: Codec::MP3,
            bit_depth: 16,
            sample_rate: 48_000,
            normalize: false,
            lufs_target: -14.0,
            bitrate_kbps: 127,
        });
        assert_eq!(orchestrator.jobs.len(), 2);
        assert_eq!(orchestrator.jobs[0].bitrate_kbps, 320);
        assert_eq!(orchestrator.jobs[1].bitrate_kbps, 256);
    }

    #[test]
    fn selection_normalization_and_dither_are_deterministic() {
        let source = [0.25_f32, -0.5, 0.75, -1.0, 0.5, 0.0];
        assert_eq!(
            select_frame_range(&source, 2, 1, 2).unwrap(),
            vec![0.75, -1.0]
        );
        assert_eq!(
            select_frame_range(&source, 2, 2, 4),
            Err(WavExportError::InvalidTask)
        );
        let normalized = prepare_export_buffer(&source, 16, true, false).unwrap();
        assert!(
            (normalized
                .iter()
                .fold(0.0_f32, |peak, value| peak.max(value.abs()))
                - 1.0)
                .abs()
                < 0.001
        );
        let first = prepare_export_buffer(&source, 16, false, true).unwrap();
        let second = prepare_export_buffer(&source, 16, false, true).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn loudness_normalization_reaches_the_broadcast_target() {
        let frames = 96_000usize;
        let mut source = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let sample =
                0.5 * (2.0 * std::f32::consts::PI * 1000.0 * frame as f32 / 48_000.0).sin();
            source.push(sample);
            source.push(sample);
        }
        let before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        let normalized =
            prepare_loudness_normalized_export_buffer(&source, 24, 48_000, 2, -23.0, false)
                .unwrap();
        let after = integrated_lufs_for_export(&normalized, 2, 48_000).unwrap();
        assert!(before > after);
        assert!(
            (after - (-23.0)).abs() < 0.5,
            "before {before}, after {after}"
        );
        assert!(normalized
            .iter()
            .all(|sample| sample.is_finite() && sample.abs() <= 1.0));
    }

    fn sine_programme(amplitude: f32) -> Vec<f32> {
        let frames = 96_000usize;
        let mut source = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let sample =
                amplitude * (2.0 * std::f32::consts::PI * 1000.0 * frame as f32 / 48_000.0).sin();
            source.push(sample);
            source.push(sample);
        }
        source
    }

    /// Independent oversampled-true-peak remeasurement for tests:
    /// every channel is deinterleaved into its own plane and run
    /// through a fresh shared FIR oversampler against silence, and
    /// the per-channel maxima (each floored by its sample peak) are
    /// combined for the whole interleaved buffer. Deliberately
    /// channel-by-channel rather than the production path's
    /// neighbour pairing, so a pairing/channel slip in the fallback
    /// cannot hide behind the same grouping here.
    fn oversampled_true_peak_db_for_test(samples: &[f32], channels: u16) -> f32 {
        let channels = channels as usize;
        let frames = samples.len() / channels;
        let mut peak = 0.0_f32;
        for channel in 0..channels {
            let plane: Vec<f32> = (0..frames)
                .map(|frame| samples[frame * channels + channel])
                .collect();
            let silence = vec![0.0_f32; frames];
            let mut oversampler = crate::master_meter::TruePeakOversampler::new();
            let (left, right) = oversampler.process_block(&plane, &silence);
            peak = peak.max(left).max(right);
        }
        20.0 * peak.log10()
    }

    #[test]
    fn loudness_normalization_rises_to_streaming_target_under_ceiling() {
        // Quiet programme: normalization must gain UP to -14 LUFS while
        // keeping the peak at or below the -1 dBTP export ceiling, and
        // must leave the source buffer (the project render) untouched —
        // the gain lands on the exported copy only.
        let source = sine_programme(0.05);
        let untouched = source.clone();
        let before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        let normalized =
            prepare_loudness_normalized_export_buffer(&source, 24, 48_000, 2, -14.0, false)
                .unwrap();
        let after = integrated_lufs_for_export(&normalized, 2, 48_000).unwrap();
        assert!(after > before, "before {before}, after {after}");
        assert!(
            (after - (-14.0)).abs() < 0.5,
            "before {before}, after {after}"
        );
        let ceiling = 10f32.powf(EXPORT_LOUDNESS_CEILING_DBTP / 20.0);
        let peak = normalized.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
        assert!(peak <= ceiling + 1e-5, "peak {peak} over ceiling {ceiling}");
        assert_eq!(source, untouched);
    }

    #[test]
    fn loudness_normalization_turns_down_loud_programme_to_target() {
        let source = sine_programme(0.5);
        let before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        let normalized =
            prepare_loudness_normalized_export_buffer(&source, 24, 48_000, 2, -23.0, false)
                .unwrap();
        let after = integrated_lufs_for_export(&normalized, 2, 48_000).unwrap();
        assert!(after < before, "before {before}, after {after}");
        assert!(
            (after - (-23.0)).abs() < 0.5,
            "before {before}, after {after}"
        );
    }

    #[test]
    fn loudness_normalization_ceiling_caps_gain_on_peaky_programme() {
        // Quiet body with one hot peak: chasing -14 LUFS would drive the
        // peak through the ceiling, so the applied gain stops at the
        // ceiling and the result honestly stays below target.
        let mut source = sine_programme(0.05);
        source[2_000] = 0.9;
        source[2_001] = 0.9;
        let normalized =
            prepare_loudness_normalized_export_buffer(&source, 24, 48_000, 2, -14.0, false)
                .unwrap();
        let ceiling = 10f32.powf(EXPORT_LOUDNESS_CEILING_DBTP / 20.0);
        let peak = normalized.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
        assert!(peak <= ceiling + 1e-5, "peak {peak} over ceiling {ceiling}");
        let after = integrated_lufs_for_export(&normalized, 2, 48_000).unwrap();
        assert!(
            after < -15.0,
            "ceiling-bound result reached target: {after}"
        );
    }

    #[test]
    fn loudness_normalization_refuses_silence_honestly() {
        let silence = vec![0.0f32; 48_000 * 2];
        assert_eq!(
            prepare_loudness_normalized_export_buffer(&silence, 16, 48_000, 2, -14.0, false),
            Err(WavExportError::SilentBuffer)
        );
        assert_eq!(silence, vec![0.0f32; 48_000 * 2]);
    }

    #[test]
    fn loudness_ceiling_for_target_reads_the_preset_table_strictest_first() {
        use crate::loudness::LoudnessPreset;
        // Every preset's own target resolves through the table; the
        // shared −24 LUFS target takes ATSC's stricter −2 dBTP, never
        // the Japanese Broadcast −1.0 (target-only callers must not
        // publish over any ceiling their target names).
        for preset in LoudnessPreset::ALL {
            let (target, ceiling) = preset.limits();
            let strictest = LoudnessPreset::ALL
                .iter()
                .filter(|candidate| candidate.limits().0 == target)
                .map(|candidate| candidate.limits().1)
                .fold(f32::INFINITY, f32::min);
            assert_eq!(loudness_ceiling_for_target(target), strictest, "{preset:?}");
            assert!(strictest <= ceiling);
        }
        assert_eq!(loudness_ceiling_for_target(-24.0), -2.0);
        assert_eq!(loudness_ceiling_for_target(-14.0), -1.0);
        // No preset names these targets: the −1 dBTP fallback applies.
        assert_eq!(loudness_ceiling_for_target(-9.0), EXPORT_LOUDNESS_CEILING_DBTP);
        assert_eq!(loudness_ceiling_for_target(-30.0), EXPORT_LOUDNESS_CEILING_DBTP);
    }

    #[test]
    fn true_peak_measurement_sees_inter_sample_peaks() {
        // 6 kHz sine at 48 kHz on a π/8-offset phase grid: the
        // highest *sample* is A·cos(π/8) ≈ 0.924·A, but the waveform
        // peak between samples is A. The cumulative true-peak measure
        // must report the inter-sample peak, not the sample peak.
        let amplitude = 0.8f32;
        let frames = 48_000usize;
        let mut source = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let sample = amplitude
                * (std::f32::consts::FRAC_PI_8 + std::f32::consts::FRAC_PI_4 * frame as f32)
                    .cos();
            source.push(sample);
            source.push(sample);
        }
        let sample_peak_db = 20.0
            * source
                .iter()
                .fold(0.0_f32, |peak, s| peak.max(s.abs()))
                .log10();
        let true_peak_db = true_peak_for_export(&source, 2, 48_000).unwrap();
        let waveform_peak_db = 20.0 * amplitude.log10();
        assert!(
            true_peak_db > sample_peak_db + 0.3,
            "true peak {true_peak_db} must exceed sample peak {sample_peak_db}"
        );
        assert!(
            (true_peak_db - waveform_peak_db).abs() < 1.5,
            "true peak {true_peak_db} vs waveform peak {waveform_peak_db}"
        );
    }

    #[test]
    fn loudness_normalization_caps_by_true_peak_not_sample_peak() {
        // Quiet body (normalizing up wants many dB) carrying one
        // short hot segment whose inter-sample peak sits above its
        // sample peak: capping by sample peak would publish true
        // peak over the ceiling, capping by true peak must not. The
        // segment is short enough (5 ms) that the gated integrated
        // stays dominated by the body, so the requested delta is
        // large and only the ceiling can stop it.
        let mut source = sine_programme(0.1);
        for frame in 48_000..48_240 {
            let sample = 0.8
                * (std::f32::consts::FRAC_PI_8 + std::f32::consts::FRAC_PI_4 * frame as f32)
                    .cos();
            source[frame * 2] = sample;
            source[frame * 2 + 1] = sample;
        }
        let source_true_peak_db = true_peak_for_export(&source, 2, 48_000).unwrap();
        let source_sample_peak_db = 20.0
            * source
                .iter()
                .fold(0.0_f32, |peak, s| peak.max(s.abs()))
                .log10();
        assert!(
            source_true_peak_db > source_sample_peak_db + 0.3,
            "precondition: segment true peak {source_true_peak_db} over sample peak \
             {source_sample_peak_db}"
        );
        let normalized = prepare_loudness_normalized_export_buffer_with_ceiling(
            &source, 24, 48_000, 2, -14.0, -1.0, false,
        )
        .unwrap();
        let true_peak_db = true_peak_for_export(&normalized, 2, 48_000).unwrap();
        assert!(
            true_peak_db <= -1.0 + 0.01,
            "true peak after gain {true_peak_db} over the −1 dBTP ceiling"
        );
        // The cap genuinely engaged: the quiet body does not reach
        // the −14 LUFS target through the hot segment's ceiling.
        let after = integrated_lufs_for_export(&normalized, 2, 48_000).unwrap();
        assert!(after < -14.5, "ceiling-bound result reached target: {after}");
    }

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
}
