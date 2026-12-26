

#[no_mangle]
pub unsafe extern "C" fn hirari_time_signature_remove(
    source: *const std::ffi::c_void,
    signature_count: usize,
    output: *mut std::ffi::c_void,
    output_capacity: usize,
    beat: f64,
    sample_rate: f64,
) -> usize {
    if source.is_null()
        || output.is_null()
        || signature_count <= 1
        || output_capacity < signature_count
        || !beat.is_finite()
        || beat <= 0.0
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
    {
        return 0;
    }
    let mut candidate =
        std::slice::from_raw_parts(source.cast::<NativeTimeSignatureEvent>(), signature_count)
            .to_vec();
    let Some(index) = candidate
        .iter()
        .position(|event| (event.beat - beat).abs() < 1.0e-9)
    else {
        return 0;
    };
    candidate.remove(index);
    std::slice::from_raw_parts_mut(output.cast::<NativeTimeSignatureEvent>(), candidate.len())
        .copy_from_slice(&candidate);
    candidate.len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_time_signature_find(
    signatures: *const std::ffi::c_void,
    signature_count: usize,
    beat: f64,
    output: *mut std::ffi::c_void,
) -> bool {
    if signatures.is_null()
        || signature_count == 0
        || output.is_null()
        || !beat.is_finite()
        || beat < 0.0
    {
        return false;
    }
    let signatures = std::slice::from_raw_parts(
        signatures.cast::<NativeTimeSignatureEvent>(),
        signature_count,
    );
    let Some(event) = signatures
        .iter()
        .find(|event| (event.beat - beat).abs() < 1.0e-9)
    else {
        return false;
    };
    *output.cast::<NativeTimeSignatureEvent>() = *event;
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_add_event_at_sample(
    source: *const std::ffi::c_void,
    event_count: usize,
    output: *mut std::ffi::c_void,
    output_capacity: usize,
    sample_pos: u64,
    bpm: f64,
    ramp: bool,
    sample_rate: f64,
) -> usize {
    // This kernel commits the event the map wrapper then anchors at
    // `sample_rate`, so it admits the shared rate range and the project
    // BPM range (20..=300) like `hirari_tempo_replace_events_at_beats`,
    // instead of any positive value the contracts later refuse. The
    // pure conversion kernels keep their own guards untouched.
    if output.is_null()
        || output_capacity < event_count.saturating_add(1)
        || !bpm.is_finite()
        || !(20.0..=300.0).contains(&bpm)
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
        || (event_count > 0 && source.is_null())
    {
        return 0;
    }
    let mut candidate = if event_count == 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts(source.cast::<NativeTempoMapEvent>(), event_count).to_vec()
    };
    let index = candidate.partition_point(|event| event.sample_pos < sample_pos);
    if candidate
        .get(index)
        .is_some_and(|event| event.sample_pos == sample_pos)
    {
        candidate[index].bpm = bpm;
        candidate[index].ramp = ramp;
    } else {
        candidate.insert(
            index,
            NativeTempoMapEvent {
                sample_pos,
                bpm,
                ramp,
                world_beats: 0.0,
            },
        );
    }
    recalculate_tempo_events(&mut candidate, sample_rate);
    std::slice::from_raw_parts_mut(output.cast::<NativeTempoMapEvent>(), candidate.len())
        .copy_from_slice(&candidate);
    candidate.len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_remove_event_at_sample(
    source: *const std::ffi::c_void,
    event_count: usize,
    output: *mut std::ffi::c_void,
    output_capacity: usize,
    sample_pos: u64,
    sample_rate: f64,
) -> usize {
    if source.is_null()
        || output.is_null()
        || output_capacity < event_count
        || event_count <= 1
        || sample_pos == 0
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
    {
        return 0;
    }
    let mut candidate =
        std::slice::from_raw_parts(source.cast::<NativeTempoMapEvent>(), event_count).to_vec();
    let index = candidate.partition_point(|event| event.sample_pos < sample_pos);
    if candidate
        .get(index)
        .is_none_or(|event| event.sample_pos != sample_pos)
    {
        return 0;
    }
    candidate.remove(index);
    recalculate_tempo_events(&mut candidate, sample_rate);
    std::slice::from_raw_parts_mut(output.cast::<NativeTempoMapEvent>(), candidate.len())
        .copy_from_slice(&candidate);
    candidate.len()
}

#[path = "../tempo_recalc.rs"]
mod recalc;
pub(crate) use recalc::*;

fn safe_native_sample_offset(base: u64, offset: f64) -> u64 {
    if offset.is_finite() && offset > 0.0 {
        // Project documents persist beat positions, while the native map is
        // sample-accurate. Truncating a value that is only a few ULPs below an
        // integer moves the event one sample earlier on every save/load cycle.
        // Nearest-sample quantization makes beat -> sample -> beat stable.
        base.saturating_add(offset.round() as u64)
    } else {
        base
    }
}

#[path = "../tempo_orchestrator.rs"]
mod orchestrator;
pub use orchestrator::{TapTempo, TempoOrchestrator};

#[cfg(test)]
mod commit_gate_tests {
    use super::*;

    fn sentinel_event() -> NativeTempoMapEvent {
        NativeTempoMapEvent {
            sample_pos: 999,
            bpm: 999.0,
            ramp: true,
            world_beats: 9.0,
        }
    }

    #[test]
    fn clear_refuses_out_of_shared_ranges_without_touching_events_or_anchor() {
        let map = hirari_tempo_map_create();
        assert!(!map.is_null());
        unsafe {
            assert!(hirari_tempo_map_clear(map, 48_000.0, 120.0));
            for (rate, bpm) in [
                (100.0, 120.0),
                (7_999.9, 120.0),
                (384_000.1, 120.0),
                (1.0e9, 120.0),
                (f64::NAN, 120.0),
                (48_000.0, 0.0),
                (48_000.0, 19.9),
                (48_000.0, 300.1),
                (48_000.0, 1_000.0),
                (48_000.0, f64::INFINITY),
            ] {
                assert!(
                    !hirari_tempo_map_clear(map, rate, bpm),
                    "rate {rate} / bpm {bpm} must be refused"
                );
                assert_eq!(
                    hirari_tempo_map_get_event_count(map),
                    1,
                    "a refused clear at {rate}/{bpm} must keep the seeded event"
                );
                assert_eq!(
                    recorded_sample_rate(map),
                    Some(48_000.0),
                    "a refused clear at {rate}/{bpm} must not re-anchor the rate"
                );
                let mut event = sentinel_event();
                assert!(hirari_tempo_map_get_event_at(
                    map,
                    0,
                    (&mut event as *mut NativeTempoMapEvent).cast::<std::ffi::c_void>(),
                ));
                assert_eq!(event.bpm, 120.0, "the seeded base tempo must survive");
            }
            // The map wrapper commits through the same ranges.
            assert!(!hirari_tempo_map_add_tempo(map, 48_000, 1_000.0, 48_000.0, false));
            assert!(!hirari_tempo_map_add_tempo(map, 48_000, 120.0, 100.0, false));
            assert_eq!(hirari_tempo_map_get_event_count(map), 1);
            // Both shared bounds still clear and anchor.
            assert!(hirari_tempo_map_clear(map, crate::dsp_limits::MIN_SAMPLE_RATE, 20.0));
            assert_eq!(
                recorded_sample_rate(map),
                Some(crate::dsp_limits::MIN_SAMPLE_RATE)
            );
            assert!(hirari_tempo_map_clear(map, crate::dsp_limits::MAX_SAMPLE_RATE, 300.0));
            assert_eq!(
                recorded_sample_rate(map),
                Some(crate::dsp_limits::MAX_SAMPLE_RATE)
            );
            hirari_tempo_map_destroy(map);
        }
    }

    #[test]
    fn add_event_refuses_out_of_shared_ranges_without_writing() {
        for (rate, bpm) in [
            (100.0, 120.0),
            (7_999.9, 120.0),
            (384_000.1, 120.0),
            (f64::NAN, 120.0),
            (48_000.0, 0.0),
            (48_000.0, 19.9),
            (48_000.0, 300.1),
            (48_000.0, f64::NEG_INFINITY),
        ] {
            let mut output = [sentinel_event(), sentinel_event()];
            let count = unsafe {
                hirari_tempo_add_event_at_sample(
                    std::ptr::null(),
                    0,
                    output.as_mut_ptr().cast(),
                    output.len(),
                    0,
                    bpm,
                    false,
                    rate,
                )
            };
            assert_eq!(count, 0, "rate {rate} / bpm {bpm} must be refused");
            assert_eq!(
                (output[0].sample_pos, output[0].bpm, output[0].world_beats),
                (999, 999.0, 9.0),
                "a refused add at {rate}/{bpm} must not write the output"
            );
        }
        for (rate, bpm) in [
            (crate::dsp_limits::MIN_SAMPLE_RATE, 20.0),
            (48_000.0, 120.0),
            (crate::dsp_limits::MAX_SAMPLE_RATE, 300.0),
        ] {
            let mut output = [sentinel_event(), sentinel_event()];
            let count = unsafe {
                hirari_tempo_add_event_at_sample(
                    std::ptr::null(),
                    0,
                    output.as_mut_ptr().cast(),
                    output.len(),
                    0,
                    bpm,
                    false,
                    rate,
                )
            };
            assert_eq!(count, 1, "rate {rate} / bpm {bpm} must commit");
            assert_eq!(output[0].bpm, bpm);
        }
    }

    #[test]
    fn rescale_and_edits_follow_the_shared_sample_rate_range() {
        let map = hirari_tempo_map_create();
        assert!(!map.is_null());
        unsafe {
            assert!(hirari_tempo_map_clear(map, 48_000.0, 120.0));
            assert!(hirari_tempo_map_add_tempo(map, 48_000, 140.0, 48_000.0, false));
            for rejected in [100.0, 7_999.9, 384_000.1, 1.0e9] {
                assert!(!hirari_tempo_map_rescale_for_sample_rate(map, rejected));
                assert_eq!(recorded_sample_rate(map), Some(48_000.0));
                let mut event = sentinel_event();
                assert!(hirari_tempo_map_get_event_at(
                    map,
                    48_000,
                    (&mut event as *mut NativeTempoMapEvent).cast::<std::ffi::c_void>(),
                ));
                assert_eq!(event.sample_pos, 48_000);
            }
            assert!(hirari_tempo_map_rescale_for_sample_rate(
                map,
                crate::dsp_limits::MIN_SAMPLE_RATE
            ));
            assert_eq!(
                recorded_sample_rate(map),
                Some(crate::dsp_limits::MIN_SAMPLE_RATE)
            );
            assert!(hirari_tempo_map_rescale_for_sample_rate(
                map,
                crate::dsp_limits::MAX_SAMPLE_RATE
            ));
            assert_eq!(
                recorded_sample_rate(map),
                Some(crate::dsp_limits::MAX_SAMPLE_RATE)
            );
            hirari_tempo_map_destroy(map);
        }
    }

    #[test]
    fn signature_and_sample_removals_follow_the_shared_sample_rate_range() {
        let mut signatures = [
            NativeTimeSignatureEvent {
                sample_pos: 0,
                numerator: 4,
                denominator: 4,
                beat: 0.0,
            },
            NativeTimeSignatureEvent {
                sample_pos: 0,
                numerator: 4,
                denominator: 4,
                beat: 0.0,
            },
        ];
        unsafe {
            let count = hirari_time_signature_add(
                std::ptr::null(),
                0,
                signatures.as_mut_ptr().cast(),
                signatures.len(),
                std::ptr::null(),
                0,
                1.0,
                3,
                4,
                48_000.0,
            );
            assert_eq!(count, 1);
            let added = hirari_time_signature_add(
                signatures.as_ptr().cast(),
                1,
                signatures.as_mut_ptr().cast(),
                signatures.len(),
                std::ptr::null(),
                0,
                2.0,
                6,
                8,
                48_000.0,
            );
            assert_eq!(added, 2);
            for rejected in [100.0, 7_999.9, 384_000.1] {
                let mut refused = [
                    NativeTimeSignatureEvent {
                        sample_pos: 999,
                        numerator: 9,
                        denominator: 9,
                        beat: 9.0,
                    },
                    NativeTimeSignatureEvent {
                        sample_pos: 999,
                        numerator: 9,
                        denominator: 9,
                        beat: 9.0,
                    },
                ];
                assert_eq!(
                    hirari_time_signature_add(
                        std::ptr::null(),
                        0,
                        refused.as_mut_ptr().cast(),
                        refused.len(),
                        std::ptr::null(),
                        0,
                        1.0,
                        3,
                        4,
                        rejected,
                    ),
                    0
                );
                assert_eq!(refused[0].sample_pos, 999);
                assert_eq!(
                    hirari_time_signature_remove(
                        signatures.as_ptr().cast(),
                        2,
                        refused.as_mut_ptr().cast(),
                        refused.len(),
                        2.0,
                        rejected,
                    ),
                    0
                );
                assert_eq!(refused[0].sample_pos, 999);
            }
            let removed = hirari_time_signature_remove(
                signatures.as_ptr().cast(),
                2,
                signatures.as_mut_ptr().cast(),
                signatures.len(),
                2.0,
                48_000.0,
            );
            assert_eq!(removed, 1);
        }
        let mut events = [
            NativeTempoMapEvent {
                sample_pos: 0,
                bpm: 120.0,
                ramp: false,
                world_beats: 0.0,
            },
            NativeTempoMapEvent {
                sample_pos: 48_000,
                bpm: 140.0,
                ramp: false,
                world_beats: 2.0,
            },
        ];
        unsafe {
            for rejected in [100.0, 7_999.9, 384_000.1] {
                let mut refused = [sentinel_event(), sentinel_event()];
                assert_eq!(
                    hirari_tempo_remove_event_at_sample(
                        events.as_ptr().cast(),
                        2,
                        refused.as_mut_ptr().cast(),
                        refused.len(),
                        48_000,
                        rejected,
                    ),
                    0
                );
                assert_eq!(refused[0].sample_pos, 999);
            }
            let removed = hirari_tempo_remove_event_at_sample(
                events.as_ptr().cast(),
                2,
                events.as_mut_ptr().cast(),
                events.len(),
                48_000,
                48_000.0,
            );
            assert_eq!(removed, 1);
            assert_eq!(events[0].sample_pos, 0);
        }
    }
}
