

// Batch 516: the tremolo slash count persists on the note
// contract (additive field): nonzero counts serialize, zero
// stays byte-identical, legacy documents load as none, and
// validate bounds the count to 0..=3.
#[test]
fn note_tremolo_persists_validates_bounds_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
        lyric: String::new(),
        phoneme: String::new(),
        pitch_curve_cents: Vec::new(),
        vibrato_depth_cents: 0,
        vibrato_rate_millihz: 5_000,
        portamento_samples: 0,
        probability: 100,
        repeat_count: 1,
        take_id: 0,
        voice: 0,
        grace: false,
        stem_up: None,
        fermata: false,
        volta: 0,
        slur_start: false,
        slur_end: false,
        hairpin: 0,
        breath: false,
        ottava: 0,
        ornament: 0,
        arpeggio: false,
        tremolo: 0,
        gliss_start: false,
        gliss_end: false,
        cue: false,
        harmonic: false,
        fingering: 0,
        let_ring: false,
        slash_head: false,
        string_number: 0,
        parenthesized: false,
        note_expression: Vec::new(),
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("tremolo"),
        "plain note must not serialize tremolo: {plain}"
    );
    assert!(note.validate().is_ok());
    note.tremolo = 2;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"tremolo\":2"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert_eq!(back.tremolo, 2);
    let legacy = marked.replace(",\"tremolo\":2", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.tremolo, 0);
    note.tremolo = 4;
    assert!(note.validate().is_err(), "tremolo 4 must refuse validation");
}

// Batch 517: glissando flags persist on the note contract
// (additive fields): set flags serialize, unset stays
// byte-identical, legacy documents load unmarked.
#[test]
fn note_gliss_flags_persist_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
        lyric: String::new(),
        phoneme: String::new(),
        pitch_curve_cents: Vec::new(),
        vibrato_depth_cents: 0,
        vibrato_rate_millihz: 5_000,
        portamento_samples: 0,
        probability: 100,
        repeat_count: 1,
        take_id: 0,
        voice: 0,
        grace: false,
        stem_up: None,
        fermata: false,
        volta: 0,
        slur_start: false,
        slur_end: false,
        hairpin: 0,
        breath: false,
        ottava: 0,
        ornament: 0,
        arpeggio: false,
        tremolo: 0,
        gliss_start: false,
        gliss_end: false,
        cue: false,
        harmonic: false,
        fingering: 0,
        let_ring: false,
        slash_head: false,
        string_number: 0,
        parenthesized: false,
        note_expression: Vec::new(),
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("gliss"),
        "plain note must not serialize gliss flags: {plain}"
    );
    note.gliss_start = true;
    note.gliss_end = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(
        marked.contains("\"gliss_start\":true") && marked.contains("\"gliss_end\":true"),
        "{marked}"
    );
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.gliss_start && back.gliss_end);
    let legacy = marked
        .replace(",\"gliss_start\":true", "")
        .replace(",\"gliss_end\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.gliss_start && !legacy_note.gliss_end);
}

// Batch 518: the cue flag persists on the note contract
// (additive field): marked notes serialize with `"cue":true`,
// plain notes (and legacy documents without the field) stay
// byte-identical and load unmarked.
#[test]
fn note_cue_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
        lyric: String::new(),
        phoneme: String::new(),
        pitch_curve_cents: Vec::new(),
        vibrato_depth_cents: 0,
        vibrato_rate_millihz: 5_000,
        portamento_samples: 0,
        probability: 100,
        repeat_count: 1,
        take_id: 0,
        voice: 0,
        grace: false,
        stem_up: None,
        fermata: false,
        volta: 0,
        slur_start: false,
        slur_end: false,
        hairpin: 0,
        breath: false,
        ottava: 0,
        ornament: 0,
        arpeggio: false,
        tremolo: 0,
        gliss_start: false,
        gliss_end: false,
        cue: false,
        harmonic: false,
        fingering: 0,
        let_ring: false,
        slash_head: false,
        string_number: 0,
        parenthesized: false,
        note_expression: Vec::new(),
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("\"cue\""),
        "plain note must not serialize cue: {plain}"
    );
    note.cue = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"cue\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.cue);
    let legacy = marked.replace(",\"cue\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.cue);
}

// Batch 519: the harmonic flag persists on the note contract
// (additive field): marked notes serialize with
// `"harmonic":true`, plain notes (and legacy documents without
// the field) stay byte-identical and load unmarked.
#[test]
fn note_harmonic_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
        lyric: String::new(),
        phoneme: String::new(),
        pitch_curve_cents: Vec::new(),
        vibrato_depth_cents: 0,
        vibrato_rate_millihz: 5_000,
        portamento_samples: 0,
        probability: 100,
        repeat_count: 1,
        take_id: 0,
        voice: 0,
        grace: false,
        stem_up: None,
        fermata: false,
        volta: 0,
        slur_start: false,
        slur_end: false,
        hairpin: 0,
        breath: false,
        ottava: 0,
        ornament: 0,
        arpeggio: false,
        tremolo: 0,
        gliss_start: false,
        gliss_end: false,
        cue: false,
        harmonic: false,
        fingering: 0,
        let_ring: false,
        slash_head: false,
        string_number: 0,
        parenthesized: false,
        note_expression: Vec::new(),
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("\"harmonic\""),
        "plain note must not serialize harmonic: {plain}"
    );
    note.harmonic = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"harmonic\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.harmonic);
    let legacy = marked.replace(",\"harmonic\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.harmonic);
}

// Batch 520: in-environment long-session soak (ignored by
// default; run explicitly with --ignored on a host). Repeatedly
// bounces a small project through the offline render path and
// pins the invariants a long session needs: every bounce
// succeeds, output size stays identical, and RSS growth after
// warm-up stays bounded (no per-bounce leak).
#[test]
#[ignore = "long-session soak: run explicitly with --ignored"]
fn long_session_bounce_soak_is_stable() {
    let fixture = CoreProjectLoadFixture::new("soak");
    let core = &fixture.core;
    let audio = core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("soak-tone.wav");
    write_test_tone_wav(&wav, 48_000, 48_000 * 4);
    assert!(core.add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let midi = core.add_midi_track();
    assert_ne!(midi, 0);
    for beat in 0..8 {
        let start = core.beats_to_samples(f64::from(beat));
        core.set_midi_note(
            midi,
            60 + (beat % 4) as u8 * 2,
            90,
            start,
            core.beats_to_samples(f64::from(beat) + 0.9) - start,
        );
    }
    let rss_kb = || {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status.lines().find_map(|line| {
                    line.strip_prefix("VmRSS:")
                        .and_then(|rest| rest.trim().strip_suffix(" kB"))
                        .and_then(|value| value.trim().parse::<u64>().ok())
                })
            })
            .unwrap_or(0)
    };
    let bounce_path = fixture.directory.join("soak-bounce.wav");
    let mut expected_len: Option<u64> = None;
    let mut warm_rss_kb = 0u64;
    for iteration in 0..48 {
        assert!(
            core.bounce_project(bounce_path.to_str().unwrap(), 0),
            "soak bounce {iteration} must succeed"
        );
        let len = std::fs::metadata(&bounce_path).unwrap().len();
        assert!(len > 44, "soak bounce {iteration} wrote audio (len {len})");
        match expected_len {
            None => expected_len = Some(len),
            Some(expected) => assert_eq!(len, expected, "bounce {iteration} length drifted"),
        }
        if iteration == 2 {
            warm_rss_kb = rss_kb();
        }
    }
    let final_rss_kb = rss_kb();
    let growth_kb = final_rss_kb.saturating_sub(warm_rss_kb);
    eprintln!(
        "soak: warm_rss={warm_rss_kb} kB final_rss={final_rss_kb} kB growth={growth_kb} kB out_len={}",
        expected_len.unwrap_or(0)
    );
    assert!(
        growth_kb < 512 * 1024,
        "RSS growth over 48 bounces must stay bounded: {growth_kb} kB"
    );
    let _ = std::fs::remove_file(&bounce_path);
}

// Batch 549: large-project soak (ignored by default; run
// explicitly with --ignored on a host). Builds a 64-track
// project (32 audio regions + 32 MIDI tracks), then runs
// save -> load -> bounce cycles on fresh cores, pinning:
// every cycle succeeds, the track count survives the round
// trip, bounce length is identical, and RSS growth after
// the first cycle stays bounded.
#[test]
#[ignore = "large-project soak: run explicitly with --ignored"]
fn large_project_save_load_bounce_cycles_are_stable() {
    let fixture = CoreProjectLoadFixture::new("large-soak");
    let core = &fixture.core;
    let wav = fixture.directory.join("large-tone.wav");
    write_test_tone_wav(&wav, 48_000, 48_000 * 4);
    for _ in 0..32 {
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        assert!(core.add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    }
    for track_index in 0..32u32 {
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        for beat in 0..16 {
            let start = core.beats_to_samples(f64::from(beat) * 2.0);
            core.set_midi_note(
                midi,
                48 + ((beat + track_index) % 24) as u8,
                90,
                start,
                core.beats_to_samples(f64::from(beat) * 2.0 + 0.9) - start,
            );
        }
    }
    assert_eq!(
        fixture.document().tracks.len(),
        64,
        "64 tracks before cycling"
    );

    let rss_kb = || {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status.lines().find_map(|line| {
                    line.strip_prefix("VmRSS:")
                        .and_then(|rest| rest.trim().strip_suffix(" kB"))
                        .and_then(|value| value.trim().parse::<u64>().ok())
                })
            })
            .unwrap_or(0)
    };
    let bounce_path = fixture.directory.join("large-soak-bounce.wav");
    let mut expected_len: Option<u64> = None;
    let mut warm_rss_kb = 0u64;
    for cycle in 0..6 {
        assert!(
            core.save_project(&fixture.path),
            "large soak save cycle {cycle} must succeed"
        );
        let fresh =
            crate::HirariCore::new_offline().expect("fresh offline Core must initialize");
        assert!(
            fresh.load_project(&fixture.path),
            "large soak load cycle {cycle} must succeed"
        );
        let document = fresh
            .project_document_snapshot_v2("large-soak", fresh.get_tempo())
            .expect("fresh document snapshot must succeed");
        assert_eq!(
            document.tracks.len(),
            64,
            "track count survived cycle {cycle}"
        );
        assert!(
            fresh.bounce_project(bounce_path.to_str().unwrap(), 0),
            "large soak bounce cycle {cycle} must succeed"
        );
        let len = std::fs::metadata(&bounce_path).unwrap().len();
        assert!(len > 44, "bounce cycle {cycle} wrote audio (len {len})");
        match expected_len {
            None => expected_len = Some(len),
            Some(expected) => {
                assert_eq!(len, expected, "bounce length drifted at cycle {cycle}")
            }
        }
        if cycle == 0 {
            warm_rss_kb = rss_kb();
        }
    }
    let final_rss_kb = rss_kb();
    let growth_kb = final_rss_kb.saturating_sub(warm_rss_kb);
    eprintln!(
        "large-soak: tracks=64 cycles=6 out_len={} warm_rss={warm_rss_kb} kB final_rss={final_rss_kb} kB growth={growth_kb} kB",
        expected_len.unwrap_or(0)
    );
    assert!(
        growth_kb < 512 * 1024,
        "RSS growth over 6 large cycles must stay bounded: {growth_kb} kB"
    );
    let _ = std::fs::remove_file(&bounce_path);
}

// Batch 554: the center-stem prototype wired as an explicit
// offline file separation. A synthetic stereo mix (centered
// 750 Hz tone + opposite-phase 2250 Hz tone at 48 kHz, both
// bin-centered for a 2048 FFT) must land the center tone in
// the vocal file and the side tone in the accompaniment,
// with the two outputs reconstructing the mix.
#[test]
fn center_stem_separation_writes_vocal_and_accompaniment_wavs() {
    let fixture = CoreProjectLoadFixture::new("center-sep");
    let core = &fixture.core;
    let frames = 16384usize;
    let mut mix = vec![0.0f32; frames * 2];
    for i in 0..frames {
        let t = i as f64 / 48_000.0;
        let center = 0.5 * (2.0 * std::f64::consts::PI * 750.0 * t).sin();
        let side = 0.5 * (2.0 * std::f64::consts::PI * 2250.0 * t).sin();
        mix[2 * i] = (center + side) as f32;
        mix[2 * i + 1] = (center - side) as f32;
    }
    let input_path = fixture.directory.join("mix.wav");
    crate::export::write_wav_pcm16(&input_path, &mix, 48_000, 2).expect("mix wav writes");
    let vocal_path = fixture.directory.join("vocal.wav");
    let accomp_path = fixture.directory.join("accompaniment.wav");
    let document: serde_json::Value = serde_json::from_str(
        &core.separate_center_stems_diagnostic_json(
            &input_path.to_string_lossy(),
            &vocal_path.to_string_lossy(),
            &accomp_path.to_string_lossy(),
        ),
    )
    .expect("diagnostic JSON parses");
    assert_eq!(document["ok"], true, "separation succeeds: {document}");
    assert_eq!(document["backend"], "classical_center_mask_v1");
    assert_eq!(document["frames"], frames);

    let decode = |path: &std::path::Path| {
        crate::preview_audio_runtime::decode_wav(path).expect("output wav decodes")
    };
    let (vocal, vocal_rate, vocal_channels, _) = decode(&vocal_path);
    let (accomp, _, accomp_channels, _) = decode(&accomp_path);
    assert_eq!((vocal_rate.round() as u32, vocal_channels), (48_000, 2));
    assert_eq!(accomp_channels, 2);
    assert_eq!(vocal.len(), mix.len());
    assert_eq!(accomp.len(), mix.len());

    // Reconstruction within PCM16 quantization + DSP residue.
    let mut max_err = 0.0f32;
    for i in 0..mix.len() {
        max_err = max_err.max((vocal[i] + accomp[i] - mix[i]).abs());
    }
    assert!(max_err < 0.01, "reconstruction error {max_err}");

    let band_energy = |samples: &[f32], hz: f64| -> f64 {
        let lo = frames / 4;
        let hi = frames - frames / 4;
        let mut total = 0.0f64;
        for channel in 0..2 {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for i in lo..hi {
                let phase = 2.0 * std::f64::consts::PI * hz * i as f64 / 48_000.0;
                let v = f64::from(samples[i * 2 + channel]);
                re += v * phase.cos();
                im -= v * phase.sin();
            }
            total += re * re + im * im;
        }
        total
    };
    let center_db =
        10.0 * (band_energy(&vocal, 750.0) / band_energy(&accomp, 750.0).max(1.0e-30)).log10();
    let side_db =
        10.0 * (band_energy(&accomp, 2250.0) / band_energy(&vocal, 2250.0).max(1.0e-30)).log10();
    eprintln!(
        "center-sep-file: center vocal/acc {center_db:.1} dB, side acc/vocal {side_db:.1} dB, max_err {max_err:e}"
    );
    assert!(center_db > 13.0, "center tone in vocal file: {center_db} dB");
    assert!(
        side_db > 13.0,
        "side tone in accompaniment file: {side_db} dB"
    );

    // Missing input fails as a diagnostic, not a panic.
    let failure: serde_json::Value = serde_json::from_str(
        &core.separate_center_stems_diagnostic_json(
            &fixture.directory.join("missing.wav").to_string_lossy(),
            &vocal_path.to_string_lossy(),
            &accomp_path.to_string_lossy(),
        ),
    )
    .expect("failure JSON parses");
    assert_eq!(failure["ok"], false, "missing input refused: {failure}");
}

// Batch 556: the four-plane separator wired as an offline
// file separation beside the input, measured through the
// PCM16 round trip on the synthetic band/click mix.
#[test]
fn four_stem_separation_writes_plane_wavs_beside_input() {
    let fixture = CoreProjectLoadFixture::new("four-sep");
    let core = &fixture.core;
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
    // Scale below PCM16 clipping so the file round trip is
    // quantization-only (the unscaled sum peaks near 2.5).
    for sample in &mut mix {
        *sample *= 0.3;
    }
    let input_path = fixture.directory.join("mix.wav");
    crate::export::write_wav_pcm16(&input_path, &mix, 48_000, 2).expect("mix wav writes");
    let document: serde_json::Value = serde_json::from_str(
        &core.separate_four_stems_diagnostic_json(&input_path.to_string_lossy()),
    )
    .expect("diagnostic JSON parses");
    assert_eq!(document["ok"], true, "separation succeeds: {document}");
    assert_eq!(document["backend"], "classical_four_stem_v1");
    assert_eq!(document["frames"], frames);

    let decode = |name: &str| {
        let path_str = document["paths"][name].as_str().expect("plane path present");
        let (samples, rate, channels, _) =
            crate::preview_audio_runtime::decode_wav(std::path::Path::new(path_str))
                .expect("plane wav decodes");
        assert_eq!((rate.round() as u32, channels), (48_000, 2), "{name} header");
        samples
    };
    let vocals = decode("vocals");
    let drums = decode("drums");
    let bass = decode("bass");
    let other = decode("other");
    for plane in [&vocals, &drums, &bass, &other] {
        assert_eq!(plane.len(), mix.len());
    }
    let mut max_err = 0.0f32;
    for i in 0..mix.len() {
        max_err = max_err.max((vocals[i] + drums[i] + bass[i] + other[i] - mix[i]).abs());
    }
    assert!(max_err < 0.01, "four-plane reconstruction error {max_err}");

    let band_energy = |samples: &[f32], bin: usize| -> f64 {
        let lo = frames / 4;
        let hi = frames - frames / 4;
        let mut total = 0.0f64;
        for ch in 0..2 {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for i in lo..hi {
                let phase = 2.0 * std::f64::consts::PI * bin as f64 * i as f64 / 2048.0;
                let v = f64::from(samples[i * 2 + ch]);
                re += v * phase.cos();
                im -= v * phase.sin();
            }
            total += re * re + im * im;
        }
        total
    };
    let db = |a: f64, b: f64| 10.0 * (a / b.max(1.0e-30)).log10();
    let bass_db = db(band_energy(&bass, 2), band_energy(&vocals, 2));
    let vocal_db = db(band_energy(&vocals, 32), band_energy(&other, 32));
    let other_db = db(band_energy(&other, 96), band_energy(&vocals, 96));
    eprintln!(
        "four-sep-file: bass {bass_db:.1} dB, vocal {vocal_db:.1} dB, other {other_db:.1} dB, max_err {max_err:e}"
    );
    assert!(bass_db > 13.0, "bass tone in bass file: {bass_db} dB");
    assert!(vocal_db > 13.0, "vocal tone in vocals file: {vocal_db} dB");
    assert!(other_db > 13.0, "side tone in other file: {other_db} dB");
}

// Batch 520/521: host audio/MIDI device enumeration probe
// (ignored by default; run explicitly with --ignored on a host
// with devices). Pins only the catalog contract (JSON arrays
// with uid/name entries when devices exist) — device counts
// are environment facts, printed for the record. Observed on
// the Linux dev host (2026-12-13): MIDI enumerates the real
// ALSA Midi Through endpoints. The audio catalog stays empty
// under cfg(test) by construction (engine_native.rs declines
// the device start on Linux tests) — NOT a backend failure:
// the ignored JACK duplex test in linux_jack_host_tests.rs
// drives the same PipeWire/JACK graph end to end.
#[test]
#[ignore = "requires host audio/MIDI devices: run explicitly with --ignored"]
fn host_devices_enumerate_on_this_machine() {
    // Live-driver core (not the offline fixture): the audio
    // catalog comes from the platform backend's enumeration.
    let core = crate::HirariCore::new().expect("live core must initialize");
    let audio_json = core.list_audio_devices_json();
    let audio: serde_json::Value = serde_json::from_str(&audio_json).unwrap();
    let audio_devices = audio.as_array().expect("audio catalog is an array");
    for device in audio_devices {
        assert!(device.get("uid").is_some(), "audio device entry: {device}");
        assert!(device.get("name").is_some(), "audio device entry: {device}");
    }
    eprintln!("audio devices ({}): {audio_json}", audio_devices.len());
    // The Linux JACK catalog only answers while the realtime
    // driver runs (view_list_devices_json gates on it), so
    // start playback and poll briefly before reporting.
    core.set_playing(true);
    let mut live_json = String::new();
    for _ in 0..50 {
        live_json = core.list_audio_devices_json();
        if live_json != "[]" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    eprintln!(
        "audio devices while playing (ready={}): {live_json}",
        core.is_audio_device_ready()
    );
    eprintln!(
        "driver diagnostic (silent_fallback={}): {}",
        core.is_silent_audio_fallback(),
        core.audio_driver_diagnostic_json()
    );
    if live_json != "[]" {
        let live: serde_json::Value = serde_json::from_str(&live_json).unwrap();
        let live_devices = live.as_array().expect("live audio catalog is an array");
        for device in live_devices {
            assert!(device.get("uid").is_some(), "live audio device entry: {device}");
            assert!(device.get("name").is_some(), "live audio device entry: {device}");
        }
    }
    core.set_playing(false);
    let midi_json = core.list_midi_devices_json();
    let midi: serde_json::Value = serde_json::from_str(&midi_json).unwrap();
    let midi_devices = midi.as_array().expect("midi catalog is an array");
    eprintln!("midi endpoints ({}): {midi_json}", midi_devices.len());
}

// Batch 522: the fingering digit persists on the note
// contract (additive field): nonzero digits serialize, zero
// stays byte-identical, legacy documents load as none, and
// validate bounds the digit to 0..=5.
#[test]
fn note_fingering_persists_validates_bounds_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
        lyric: String::new(),
        phoneme: String::new(),
        pitch_curve_cents: Vec::new(),
        vibrato_depth_cents: 0,
        vibrato_rate_millihz: 5_000,
        portamento_samples: 0,
        probability: 100,
        repeat_count: 1,
        take_id: 0,
        voice: 0,
        grace: false,
        stem_up: None,
        fermata: false,
        volta: 0,
        slur_start: false,
        slur_end: false,
        hairpin: 0,
        breath: false,
        ottava: 0,
        ornament: 0,
        arpeggio: false,
        tremolo: 0,
        gliss_start: false,
        gliss_end: false,
        cue: false,
        harmonic: false,
        fingering: 0,
        let_ring: false,
        slash_head: false,
        string_number: 0,
        parenthesized: false,
        note_expression: Vec::new(),
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("fingering"),
        "plain note must not serialize fingering: {plain}"
    );
    assert!(note.validate().is_ok());
    note.fingering = 3;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"fingering\":3"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert_eq!(back.fingering, 3);
    let legacy = marked.replace(",\"fingering\":3", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.fingering, 0);
    note.fingering = 6;
    assert!(note.validate().is_err(), "fingering 6 must refuse validation");
}
