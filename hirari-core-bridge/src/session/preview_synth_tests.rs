use super::*;

#[test]
fn preview_voice_params_follow_macro_targets() {
    let mid = preview_voice_params(|_| 0.5);
    assert_eq!(mid.morph, 0.5);
    assert_eq!(mid.detune_ratio, 1.0);
    assert_eq!(mid.drive, 0.75 + 0.5 * 3.0);
    assert_eq!(mid.cutoff, 0.01 + 0.5 * 0.35);
    assert_eq!(mid.resonance, 0.5 * 0.25);
    assert_eq!(mid.output_gain, 0.25 + 0.5 * 1.25);

    let low = preview_voice_params(|_| 0.0);
    assert_eq!(low.detune_ratio, 2.0_f64.powf(-0.5 * 40.0 / 1200.0));
    assert_eq!(low.output_gain, 0.25);

    let high = preview_voice_params(|_| 1.0);
    assert_eq!(high.detune_ratio, 2.0_f64.powf(0.5 * 40.0 / 1200.0));
    assert_eq!(high.drive, 3.75);
    assert_eq!(high.output_gain, 1.5);
}

#[cfg(feature = "dsp-differential-reference")]
unsafe extern "C" {
    fn hirari_preview_synth_reference_create() -> *mut c_void;
    fn hirari_preview_synth_reference_destroy(state: *mut c_void);
    fn hirari_preview_synth_reference_set_engine(state: *mut c_void, engine: u32);
    fn hirari_preview_synth_reference_reset(state: *mut c_void);
    fn hirari_preview_synth_reference_process(
        state: *mut c_void,
        events: *const MidiEventView,
        event_count: usize,
        left: *mut f32,
        right: *mut f32,
        frames: u32,
        playhead: u64,
        sample_rate: f64,
        morph: f32,
        detune_ratio: f64,
        drive: f32,
        cutoff: f32,
        resonance: f32,
        output_gain: f32,
    );
}

#[cfg(feature = "dsp-differential-reference")]
#[test]
fn fallback_voice_matches_cpp_across_waveforms_blocks_and_note_overlap() {
    let events = [
        midi(0, [0x90, 60, 100]),
        midi(13, [0x91, 67, 72]),
        midi(40, [0x90, 60, 80]),
        midi(75, [0x80, 60, 0]),
        midi(120, [0x81, 67, 0]),
        midi(180, [0x90, 72, 110]),
        midi(300, [0x80, 72, 0]),
    ];
    for engine in 0..=2 {
        let mut rust = PreviewSynth::new();
        rust.engine.store(engine, Ordering::Release);
        let cpp = unsafe { hirari_preview_synth_reference_create() };
        assert!(!cpp.is_null());
        unsafe {
            hirari_preview_synth_reference_set_engine(cpp, engine);
        }
        let mut rust_left = [0.0_f32; 384];
        let mut rust_right = [0.0_f32; 384];
        let mut cpp_left = [0.0_f32; 384];
        let mut cpp_right = [0.0_f32; 384];
        for (start, end) in [(0usize, 64usize), (64, 160), (160, 256), (256, 384)] {
            let block_events: Vec<_> = events
                .iter()
                .filter_map(|event| {
                    (event.sample_offset >= start as u64 && event.sample_offset < end as u64)
                        .then(|| MidiEventView {
                            sample_offset: event.sample_offset - start as u64,
                            size: 3,
                            data: event.data,
                            articulation_id: 0,
                        })
                })
                .collect();
            unsafe {
                rust.process(
                    block_events.as_ptr(),
                    block_events.len(),
                    rust_left[start..].as_mut_ptr(),
                    rust_right[start..].as_mut_ptr(),
                    end - start,
                    start as u64,
                    48_000.0,
                    0.37,
                    1.0004,
                    1.35,
                    0.12,
                    0.08,
                    0.91,
                );
                hirari_preview_synth_reference_process(
                    cpp,
                    block_events.as_ptr(),
                    block_events.len(),
                    cpp_left[start..].as_mut_ptr(),
                    cpp_right[start..].as_mut_ptr(),
                    (end - start) as u32,
                    start as u64,
                    48_000.0,
                    0.37,
                    1.0004,
                    1.35,
                    0.12,
                    0.08,
                    0.91,
                );
            }
        }
        unsafe {
            hirari_preview_synth_reference_destroy(cpp);
        }
        for (actual, expected) in rust_left.iter().zip(cpp_left) {
            assert!(
                (actual - expected).abs() <= 1.0e-6,
                "engine={engine}: {actual} != {expected}"
            );
        }
        assert_eq!(rust_left, rust_right);
        assert_eq!(cpp_left, cpp_right);
    }
}

#[cfg(feature = "dsp-differential-reference")]
#[test]
fn reset_clears_active_preview_voices_and_filter_history() {
    let mut rust = PreviewSynth::new();
    let cpp = unsafe { hirari_preview_synth_reference_create() };
    let event = midi(0, [0x90, 60, 127]);
    let mut rust_out = [0.0_f32; 64];
    let mut cpp_out = [0.0_f32; 64];
    unsafe {
        rust.process(
            &event,
            1,
            rust_out.as_mut_ptr(),
            rust_out.as_mut_ptr(),
            64,
            0,
            48_000.0,
            0.5,
            1.0,
            1.0,
            0.1,
            0.0,
            1.0,
        );
        hirari_preview_synth_reference_process(
            cpp,
            &event,
            1,
            cpp_out.as_mut_ptr(),
            cpp_out.as_mut_ptr(),
            64,
            0,
            48_000.0,
            0.5,
            1.0,
            1.0,
            0.1,
            0.0,
            1.0,
        );
        hirari_preview_synth_reference_reset(cpp);
    }
    rust.reset();
    let mut rust_silence = [0.0_f32; 16];
    let mut cpp_silence = [0.0_f32; 16];
    unsafe {
        rust.process(
            std::ptr::null(),
            0,
            rust_silence.as_mut_ptr(),
            rust_silence.as_mut_ptr(),
            16,
            64,
            48_000.0,
            0.5,
            1.0,
            1.0,
            0.1,
            0.0,
            1.0,
        );
        hirari_preview_synth_reference_process(
            cpp,
            std::ptr::null(),
            0,
            cpp_silence.as_mut_ptr(),
            cpp_silence.as_mut_ptr(),
            16,
            64,
            48_000.0,
            0.5,
            1.0,
            1.0,
            0.1,
            0.0,
            1.0,
        );
        hirari_preview_synth_reference_destroy(cpp);
    }
    assert_eq!(rust_silence, cpp_silence);
}

#[cfg(feature = "dsp-differential-reference")]
fn midi(sample_offset: u64, data: [u8; 3]) -> MidiEventView {
    let mut bytes = [0; 256];
    bytes[..3].copy_from_slice(&data);
    MidiEventView {
        sample_offset,
        size: 3,
        data: bytes,
        articulation_id: 0,
    }
}
fn poly_midi(sample_offset: u64, data: [u8; 3]) -> MidiEventView {
    let mut bytes = [0; 256];
    bytes[..3].copy_from_slice(&data);
    MidiEventView {
        sample_offset,
        size: 3,
        data: bytes,
        articulation_id: 0,
    }
}

#[test]
fn poly_and_fm_engines_render_audible_stereo_and_release_to_silence() {
    for (engine, preset) in [(3u32, 0u32), (3, 4), (4, 8), (4, 9), (5, 14), (5, 19)] {
        let mut synth = PreviewSynth::new();
        unsafe {
            hirari_preview_synth_set_engine(&mut synth as *mut _ as *mut c_void, engine);
            hirari_preview_synth_set_poly_preset(&mut synth as *mut _ as *mut c_void, preset);
            assert_eq!(
                hirari_preview_synth_poly_preset(&synth as *const _ as *const c_void),
                preset
            );
        }
        let events = [
            poly_midi(0, [0x90, 60, 110]),
            poly_midi(2400, [0x80, 60, 0]),
        ];
        let mut left = vec![0.0_f32; 4800];
        let mut right = vec![0.0_f32; 4800];
        unsafe {
            synth.process(
                events.as_ptr(),
                events.len(),
                left.as_mut_ptr(),
                right.as_mut_ptr(),
                4800,
                0,
                48_000.0,
                0.5,
                1.0,
                1.0,
                0.1,
                0.0,
                1.0,
            );
        }
        assert!(
            left.iter().chain(right.iter()).all(|v| v.is_finite()),
            "engine {engine} preset {preset} must stay finite"
        );
        let peak = left
            .iter()
            .chain(right.iter())
            .fold(0.0_f32, |peak, value| peak.max(value.abs()));
        assert!(
            peak > 0.005,
            "engine {engine} preset {preset} peak {peak}"
        );
        let stereo: f32 = left
            .iter()
            .zip(&right)
            .map(|(l, r)| (l - r) * (l - r))
            .sum::<f32>();
        assert!(
            stereo > 1.0e-6,
            "engine {engine} preset {preset} must carry stereo spread"
        );
        let mut tail_l = vec![0.0_f32; 72_000];
        let mut tail_r = vec![0.0_f32; 72_000];
        unsafe {
            synth.process(
                std::ptr::null(),
                0,
                tail_l.as_mut_ptr(),
                tail_r.as_mut_ptr(),
                72_000,
                4800,
                48_000.0,
                0.5,
                1.0,
                1.0,
                0.1,
                0.0,
                1.0,
            );
        }
        let tail_end_rms = (tail_l[71_000..]
            .iter()
            .map(|v| v * v)
            .sum::<f32>()
            / 1000.0)
            .sqrt();
        assert!(
            tail_end_rms < 1.0e-3,
            "engine {engine} preset {preset} release tail must decay, rms {tail_end_rms}"
        );
    }
}

#[test]
fn poly_synth_sustain_pedal_holds_notes_until_lifted() {
    let mut synth = PreviewSynth::new();
    unsafe {
        hirari_preview_synth_set_engine(&mut synth as *mut _ as *mut c_void, 3);
    }
    let held_events = [
        poly_midi(0, [0x90, 60, 110]),
        poly_midi(10, [0xb0, 64, 127]),
        poly_midi(100, [0x80, 60, 0]),
    ];
    let mut left = vec![0.0_f32; 2400];
    let mut right = vec![0.0_f32; 2400];
    unsafe {
        synth.process(
            held_events.as_ptr(),
            held_events.len(),
            left.as_mut_ptr(),
            right.as_mut_ptr(),
            2400,
            0,
            48_000.0,
            0.5,
            1.0,
            1.0,
            0.1,
            0.0,
            1.0,
        );
    }
    let mut held_l = vec![0.0_f32; 2400];
    let mut held_r = vec![0.0_f32; 2400];
    unsafe {
        synth.process(
            std::ptr::null(),
            0,
            held_l.as_mut_ptr(),
            held_r.as_mut_ptr(),
            2400,
            2400,
            48_000.0,
            0.5,
            1.0,
            1.0,
            0.1,
            0.0,
            1.0,
        );
    }
    let held_rms = (held_l.iter().map(|v| v * v).sum::<f32>() / 2400.0).sqrt();
    assert!(held_rms > 0.002, "sustained note must keep sounding: {held_rms}");
    let lift = [poly_midi(0, [0xb0, 64, 0])];
    let mut lift_l = vec![0.0_f32; 2400];
    let mut lift_r = vec![0.0_f32; 2400];
    unsafe {
        synth.process(
            lift.as_ptr(),
            lift.len(),
            lift_l.as_mut_ptr(),
            lift_r.as_mut_ptr(),
            2400,
            4800,
            48_000.0,
            0.5,
            1.0,
            1.0,
            0.1,
            0.0,
            1.0,
        );
    }
    let mut tail_l = vec![0.0_f32; 24_000];
    let mut tail_r = vec![0.0_f32; 24_000];
    unsafe {
        synth.process(
            std::ptr::null(),
            0,
            tail_l.as_mut_ptr(),
            tail_r.as_mut_ptr(),
            24_000,
            7200,
            48_000.0,
            0.5,
            1.0,
            1.0,
            0.1,
            0.0,
            1.0,
        );
    }
    let tail_end_rms = (tail_l[23_000..].iter().map(|v| v * v).sum::<f32>() / 1000.0).sqrt();
    assert!(
        tail_end_rms < 1.0e-3,
        "released sustain tail must decay: {tail_end_rms}"
    );
}

#[test]
fn poly_parameters_can_be_overridden_and_reset() {
    let mut synth = PreviewSynth::new();
    unsafe {
        hirari_preview_synth_set_engine(&mut synth as *mut _ as *mut c_void, 3);
        hirari_preview_synth_set_poly_preset(&mut synth as *mut _ as *mut c_void, 0);
    }
    assert_eq!(
        unsafe {
            hirari_preview_synth_set_poly_parameter(
                &mut synth as *mut _ as *mut c_void,
                15,
                2400.0,
            )
        },
        1
    );
    let mut snapshot = [0.0_f32; 27];
    assert_eq!(
        unsafe {
            hirari_preview_synth_snapshot_params(
                &synth as *const _ as *const c_void,
                snapshot.as_mut_ptr(),
                snapshot.len(),
            )
        },
        27
    );
    assert!((snapshot[15] - 2400.0).abs() < 1.0e-4);
    assert_eq!(
        unsafe {
            hirari_preview_synth_set_poly_parameter(
                &mut synth as *mut _ as *mut c_void,
                15,
                5.0,
            )
        },
        0,
        "cutoff below 30 Hz must be refused"
    );
    assert_eq!(
        unsafe {
            hirari_preview_synth_set_poly_parameter(
                &mut synth as *mut _ as *mut c_void,
                99,
                1.0,
            )
        },
        0
    );
    assert_eq!(
        unsafe {
            hirari_preview_synth_set_poly_parameter(
                &mut synth as *mut _ as *mut c_void,
                16,
                f32::NAN,
            )
        },
        0
    );
    unsafe {
        hirari_preview_synth_reset_poly_parameters(&mut synth as *mut _ as *mut c_void);
        hirari_preview_synth_snapshot_params(
            &synth as *const _ as *const c_void,
            snapshot.as_mut_ptr(),
            snapshot.len(),
        );
    }
    let base = crate::preview_poly_presets::preset_params(0);
    assert!((snapshot[15] - base.cutoff_hz).abs() < 1.0e-4);
    unsafe {
        hirari_preview_synth_set_poly_preset(&mut synth as *mut _ as *mut c_void, 1);
        hirari_preview_synth_snapshot_params(
            &synth as *const _ as *const c_void,
            snapshot.as_mut_ptr(),
            snapshot.len(),
        );
    }
    let pad = crate::preview_poly_presets::preset_params(1);
    assert!((snapshot[15] - pad.cutoff_hz).abs() < 1.0e-4);
}
