

    #[test]
    fn variaudio_formants_button_reports_the_segment_formant() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // 0.2 s synthetic vowel with a spectral-envelope peak near 800 Hz.
        let wav = std::env::temp_dir().join(format!(
            "hirari-formant-ui-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 9_600;
        let sample_rate = 48_000.0_f64;
        let mut amplitudes = Vec::new();
        let mut amplitude_sum = 0.0_f64;
        for harmonic in 1..80 {
            let frequency = 100.0 * harmonic as f64;
            if frequency >= sample_rate * 0.45 {
                break;
            }
            let distance = (frequency - 800.0) / 140.0;
            let amplitude = (-0.5 * distance * distance).exp() / (harmonic as f64).powf(0.3);
            amplitude_sum += amplitude;
            amplitudes.push((frequency, amplitude));
        }
        let mut bytes = Vec::with_capacity(44 + frames as usize * 2);
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for frame in 0..frames {
            let time = f64::from(frame) / sample_rate;
            let mut sample = 0.0_f64;
            for (frequency, amplitude) in &amplitudes {
                sample += amplitude * (2.0 * std::f64::consts::PI * frequency * time).sin();
            }
            let pcm = (sample / amplitude_sum * 0.8 * 32_767.0) as i16;
            bytes.extend_from_slice(&pcm.to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        assert!(core.set_region_audio_note_segment(track, clip_id as u32, 0.0, 0.2, 0.0, 0.0));

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        harness.app().transport_feedback.set(None);
        let button = harness
            .find_button_by_action("audioedit.variaudio_formants")
            .expect("formant button must paint");
        assert!(harness.click_button(button).unwrap());
        let feedback = harness
            .app()
            .transport_feedback
            .get()
            .expect("formant feedback");
        assert!(
            feedback.starts_with("FORMANTS: 1 SEGMENTS, F1 "),
            "feedback {feedback}"
        );
        assert!(feedback.ends_with(" HZ"), "feedback {feedback}");
        let _ = std::fs::remove_file(&wav);
    }
