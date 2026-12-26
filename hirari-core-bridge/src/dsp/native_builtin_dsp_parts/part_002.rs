

#[cfg(test)]
mod processor_dispatch_tests {
    use super::*;

    const BUILTINS: &[(&[u8], i32, &str, u32)] = &[
        (b"Hirari/Limiter", KIND_LIMITER, "Processor", 1),
        (b"Hirari/Compressor", KIND_COMPRESSOR, "Processor", 7),
        (b"Hirari/Gate", KIND_GATE, "Hirari Gate", 1),
        (b"Hirari/SubBass", KIND_SUB_BASS, "Processor", 1),
        (
            b"Hirari/Transient",
            KIND_TRANSIENT,
            "Hirari Transient Shaper",
            1,
        ),
        (b"Hirari/DeEsser", KIND_DEESSER, "Hirari De-Esser", 1),
        (b"Hirari/Delay", KIND_DELAY, "Hirari Delay", 1),
        (b"Hirari/Reverb", KIND_REVERB, "Hirari Reverb", 1),
        (b"Hirari/DynamicEQ", KIND_DYNAMIC_EQ, "Hirari Dynamic EQ", 1),
        (b"Hirari/MidSide", KIND_MID_SIDE, "Hirari Mid/Side", 1),
        (b"Hirari/Width", KIND_STEREO_WIDTH, "Hirari Stereo Width", 1),
        (b"Hirari/Saturation", KIND_SATURATION, "Tube Saturation", 3),
        (
            b"Hirari/EQ",
            KIND_EQ,
            "Hirari EQ",
            crate::parametric_eq::PARAM_COUNT as u32,
        ),
    ];

    #[test]
    fn path_lookup_maps_each_builtin_and_rejects_unknown() {
        for &(path, kind, _, _) in BUILTINS {
            assert_eq!(
                unsafe { hirari_native_processor_kind_for_path(path.as_ptr(), path.len()) },
                kind
            );
        }
        let unknown = b"Hirari/Unknown";
        assert_eq!(
            unsafe { hirari_native_processor_kind_for_path(unknown.as_ptr(), unknown.len()) },
            -1
        );
        assert_eq!(
            unsafe { hirari_native_processor_kind_for_path(std::ptr::null(), 0) },
            -1
        );
    }

    #[test]
    fn dispatch_metadata_matches_each_builtin_contract() {
        for &(_, kind, name, parameters) in BUILTINS {
            assert_eq!(hirari_native_processor_parameter_count(kind), parameters);
            let reported = hirari_native_processor_name(kind);
            assert!(!reported.is_null());
            assert_eq!(
                unsafe { std::ffi::CStr::from_ptr(reported) }.to_str(),
                Ok(name)
            );
            let state = hirari_native_processor_create(kind);
            assert!(!state.is_null());
            unsafe {
                // The compressor derives its latency from configured lookahead,
                // so only the fixed and zero cases are pinned here.
                if kind != KIND_COMPRESSOR {
                    let expected_latency = match kind {
                        KIND_LIMITER => 480,
                        _ => 0,
                    };
                    assert_eq!(
                        hirari_native_processor_latency_samples(kind, state),
                        expected_latency
                    );
                }
                hirari_native_processor_destroy(kind, state);
            }
        }
        assert_eq!(hirari_native_processor_parameter_count(-1), 0);
        assert!(hirari_native_processor_name(-1).is_null());
        assert!(hirari_native_processor_create(-1).is_null());
        assert_eq!(
            unsafe { hirari_native_processor_tail_samples(KIND_DELAY, std::ptr::null()) },
            65_536 * 8
        );
        assert_eq!(
            unsafe { hirari_native_processor_tail_samples(KIND_REVERB, std::ptr::null()) },
            8_192 * 24
        );
        assert_eq!(
            unsafe { hirari_native_processor_tail_samples(KIND_GATE, std::ptr::null()) },
            0
        );
    }

    #[test]
    fn parameter_names_come_from_the_effect_tables() {
        let name = |kind, id| {
            let pointer = hirari_native_processor_parameter_name(kind, id);
            unsafe { std::ffi::CStr::from_ptr(pointer) }
                .to_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(name(KIND_COMPRESSOR, 0), "Threshold");
        assert_eq!(name(KIND_COMPRESSOR, 6), "Lookahead");
        assert_eq!(name(KIND_LIMITER, 0), "Threshold");
        assert_eq!(name(KIND_SATURATION, 2), "Dry/Wet");
        assert_eq!(name(KIND_SUB_BASS, 0), "Sub Amount");
        assert_eq!(name(KIND_EQ, 19), "LPF Freq");
        assert_eq!(name(KIND_COMPRESSOR, 7), "");
        assert_eq!(name(KIND_GATE, 0), "Threshold");
    }

    #[test]
    fn dispatch_state_round_trips_each_persisted_format() {
        for &kind in &[KIND_LIMITER, KIND_COMPRESSOR, KIND_SATURATION, KIND_EQ] {
            let source = hirari_native_processor_create(kind);
            let target = hirari_native_processor_create(kind);
            assert!(!source.is_null() && !target.is_null());
            unsafe {
                hirari_native_processor_set_parameter(kind, source, 0, 0.25);
                let mut buffer = vec![0u8; 1024];
                let written = hirari_native_processor_state_save(
                    kind,
                    source,
                    1,
                    0.5,
                    7,
                    buffer.as_mut_ptr(),
                    buffer.len(),
                );
                let expected = match kind {
                    KIND_LIMITER => 4,
                    KIND_COMPRESSOR => 28,
                    KIND_EQ => {
                        crate::parametric_eq::BLOB_LEN
                            + crate::processor_state::PROCESSOR_STATE_ENVELOPE_LEN
                    }
                    _ => 32,
                };
                assert_eq!(written, expected);
                let mut bypassed = 99u8;
                let mut mix = -1.0f32;
                let mut sidechain = 99u32;
                assert!(hirari_native_processor_state_restore(
                    kind,
                    target,
                    buffer.as_ptr(),
                    written,
                    &mut bypassed,
                    &mut mix,
                    &mut sidechain,
                ));
                assert_eq!(
                    hirari_native_processor_get_parameter(kind, target, 0),
                    hirari_native_processor_get_parameter(kind, source, 0)
                );
                if matches!(kind, KIND_SATURATION | KIND_EQ) {
                    assert_eq!((bypassed, mix, sidechain), (1, 0.5, 7));
                }
                // Kinds without their own serializer fall back to the shared envelope.
                assert_eq!(
                    hirari_native_processor_state_save(
                        KIND_GATE,
                        source,
                        0,
                        1.0,
                        0,
                        buffer.as_mut_ptr(),
                        buffer.len(),
                    ),
                    0
                );
                hirari_native_processor_destroy(kind, source);
                hirari_native_processor_destroy(kind, target);
            }
        }
    }

    #[test]
    fn dispatch_lifecycle_round_trips_parameter_state() {
        let state = hirari_native_processor_create(KIND_GATE);
        assert!(!state.is_null());
        unsafe {
            hirari_native_processor_prepare(KIND_GATE, state, 48_000.0);
            hirari_native_processor_set_parameter(KIND_GATE, state, 0, 0.25);
            assert_eq!(
                hirari_native_processor_get_parameter(KIND_GATE, state, 0),
                0.25
            );
            // Ids beyond the first are ignored, matching the per-effect classes.
            hirari_native_processor_set_parameter(KIND_GATE, state, 1, 0.9);
            assert_eq!(
                hirari_native_processor_get_parameter(KIND_GATE, state, 1),
                0.0
            );
            let mut left = vec![0.5_f32; 16];
            let mut right = vec![0.5_f32; 16];
            let mut channels = [left.as_mut_ptr(), right.as_mut_ptr()];
            hirari_native_processor_process(KIND_GATE, state, channels.as_mut_ptr(), 2, 16, 120.0);
            hirari_native_processor_reset(KIND_GATE, state);
            hirari_native_processor_destroy(KIND_GATE, state);
        }
    }
}
