//! Tests split out of tempo.rs.
use super::{
    hirari_tempo_map_add_tempo, hirari_tempo_map_add_time_signature,
    hirari_tempo_map_beats_to_samples, hirari_tempo_map_clear,
    hirari_tempo_map_clear_time_signatures, hirari_tempo_map_copy_events,
    hirari_tempo_map_copy_signatures, hirari_tempo_map_create, hirari_tempo_map_destroy,
    hirari_tempo_map_get_current_bpm, hirari_tempo_map_get_event_at,
    hirari_tempo_map_get_event_count, hirari_tempo_map_get_signature_at,
    hirari_tempo_map_get_signature_count, hirari_tempo_map_remove_time_signature,
    hirari_tempo_map_rescale_for_sample_rate, hirari_tempo_map_samples_to_beats,
    hirari_tempo_map_set_current_bpm, NativeTempoMapEvent,
    NativeTimeSignatureEvent,
};

#[test]
fn rust_owned_tempo_map_matches_stateless_ffi_and_keeps_signature_snapshots() {
    let map = hirari_tempo_map_create();
    assert!(!map.is_null());
    unsafe {
        assert_eq!(hirari_tempo_map_get_current_bpm(map), 120.0);
        hirari_tempo_map_set_current_bpm(map, 137.5);
        assert_eq!(hirari_tempo_map_get_current_bpm(map), 137.5);
        assert!(hirari_tempo_map_clear(map, 48_000.0, 120.0));
        assert!(hirari_tempo_map_add_tempo(
            map, 96_000, 90.0, 48_000.0, true
        ));
        assert_eq!(hirari_tempo_map_get_event_count(map), 2);

        let mut events = [NativeTempoMapEvent {
            sample_pos: 0,
            bpm: 0.0,
            ramp: false,
            world_beats: 0.0,
        }; 2];
        assert_eq!(
            hirari_tempo_map_copy_events(map, events.as_mut_ptr().cast(), events.len()),
            2
        );
        assert_eq!(events[1].sample_pos, 96_000);
        assert!(events[1].ramp);
        assert_eq!(
            hirari_tempo_map_samples_to_beats(map, 48_000, 48_000.0),
            2.0
        );
        assert_eq!(
            hirari_tempo_map_beats_to_samples(map, 2.0, 48_000.0),
            48_000
        );

        let mut event = events[0];
        assert!(hirari_tempo_map_get_event_at(
            map,
            0,
            (&mut event as *mut NativeTempoMapEvent).cast::<std::ffi::c_void>(),
        ));
        assert_eq!(event.bpm, 120.0);

        assert!(hirari_tempo_map_add_time_signature(
            map, 4.0, 3, 4, 48_000.0
        ));
        assert_eq!(hirari_tempo_map_get_signature_count(map), 2);
        let mut signatures = [NativeTimeSignatureEvent {
            sample_pos: 0,
            numerator: 0,
            denominator: 0,
            beat: 0.0,
        }; 2];
        assert_eq!(
            hirari_tempo_map_copy_signatures(map, signatures.as_mut_ptr().cast(), signatures.len(),),
            2
        );
        assert_eq!(signatures[1].beat, 4.0);
        let mut signature = signatures[0];
        assert!(hirari_tempo_map_get_signature_at(
            map,
            4.0,
            (&mut signature as *mut NativeTimeSignatureEvent).cast::<std::ffi::c_void>(),
        ));
        assert_eq!((signature.numerator, signature.denominator), (3, 4));
        assert!(hirari_tempo_map_remove_time_signature(map, 4.0, 48_000.0));
        assert_eq!(hirari_tempo_map_get_signature_count(map), 1);
        hirari_tempo_map_destroy(map);
    }
}

#[test]
fn persisted_beat_positions_round_trip_without_sample_drift() {
    let map = hirari_tempo_map_create();
    assert!(!map.is_null());
    unsafe {
        // The signature is authored at two beats under 122 BPM, then the
        // tempo changes. Its persisted position is the original sample
        // translated through the new tempo map.
        assert!(hirari_tempo_map_clear(map, 48_000.0, 122.0));
        assert!(hirari_tempo_map_add_time_signature(
            map, 2.0, 7, 8, 48_000.0
        ));
        assert!(hirari_tempo_map_add_tempo(map, 0, 123.0, 48_000.0, false));
        let original_beat = hirari_tempo_map_samples_to_beats(map, 47_213, 48_000.0);
        assert_eq!(original_beat, 2.0163885416666663);

        assert!(hirari_tempo_map_clear(map, 48_000.0, 123.0));
        assert!(hirari_tempo_map_clear_time_signatures(map));
        assert!(hirari_tempo_map_add_time_signature(
            map,
            original_beat,
            7,
            8,
            48_000.0,
        ));
        let mut signatures = [NativeTimeSignatureEvent {
            sample_pos: 0,
            numerator: 0,
            denominator: 0,
            beat: 0.0,
        }; 2];
        assert_eq!(
            hirari_tempo_map_copy_signatures(map, signatures.as_mut_ptr().cast(), signatures.len(),),
            2
        );
        assert_eq!(signatures[1].sample_pos, 47_213);
        assert_eq!(
            hirari_tempo_map_samples_to_beats(map, signatures[1].sample_pos, 48_000.0),
            original_beat
        );

        // Tempo events use the same persisted beat representation.
        assert!(hirari_tempo_map_add_tempo(
            map, 47_213, 124.0, 48_000.0, false
        ));
        let event_beat = hirari_tempo_map_samples_to_beats(map, 47_213, 48_000.0);
        assert!(hirari_tempo_map_clear(map, 48_000.0, 123.0));
        assert!(hirari_tempo_map_add_tempo(
            map,
            hirari_tempo_map_beats_to_samples(map, event_beat, 48_000.0),
            124.0,
            48_000.0,
            false,
        ));
        let mut events = [NativeTempoMapEvent {
            sample_pos: 0,
            bpm: 0.0,
            ramp: false,
            world_beats: 0.0,
        }; 2];
        assert_eq!(
            hirari_tempo_map_copy_events(map, events.as_mut_ptr().cast(), events.len()),
            2
        );
        assert_eq!(events[1].sample_pos, 47_213);
        hirari_tempo_map_destroy(map);
    }
}

fn rescale_events_of(map: *mut std::ffi::c_void) -> Vec<NativeTempoMapEvent> {
    let count = unsafe { hirari_tempo_map_get_event_count(map) };
    let mut events = vec![
        NativeTempoMapEvent {
            sample_pos: 0,
            bpm: 0.0,
            ramp: false,
            world_beats: 0.0,
        };
        count
    ];
    assert_eq!(
        unsafe { hirari_tempo_map_copy_events(map, events.as_mut_ptr().cast(), events.len()) },
        count
    );
    events
}

fn rescale_signatures_of(map: *mut std::ffi::c_void) -> Vec<NativeTimeSignatureEvent> {
    let count = unsafe { hirari_tempo_map_get_signature_count(map) };
    let mut signatures = vec![
        NativeTimeSignatureEvent {
            sample_pos: 0,
            numerator: 0,
            denominator: 0,
            beat: 0.0,
        };
        count
    ];
    assert_eq!(
        unsafe {
            hirari_tempo_map_copy_signatures(map, signatures.as_mut_ptr().cast(), signatures.len())
        },
        count
    );
    signatures
}

/// The batch-311 gap: a two-tempo map (60 -> 120 at beat 4) authored at
/// 44.1 kHz must keep the same beat map at 48 kHz. Beat 4 is 4 s at 60 BPM
/// (176400 frames at 44.1 kHz, 192000 at 48 kHz); `world_beats` is untouched.
#[test]
fn rescale_preserves_two_tempo_beat_map_across_rate_switch() {
    let map = hirari_tempo_map_create();
    assert!(!map.is_null());
    unsafe {
        assert!(hirari_tempo_map_clear(map, 44_100.0, 60.0));
        assert!(hirari_tempo_map_add_tempo(
            map, 176_400, 120.0, 44_100.0, false
        ));
        assert!(hirari_tempo_map_add_time_signature(
            map, 4.0, 3, 4, 44_100.0
        ));
        assert_eq!(hirari_tempo_map_samples_to_beats(map, 176_400, 44_100.0), 4.0);
        assert_eq!(hirari_tempo_map_beats_to_samples(map, 4.0, 44_100.0), 176_400);
        assert_eq!(hirari_tempo_map_beats_to_samples(map, 2.0, 44_100.0), 88_200);
        assert_eq!(hirari_tempo_map_beats_to_samples(map, 6.0, 44_100.0), 220_500);

        assert!(hirari_tempo_map_rescale_for_sample_rate(map, 48_000.0));
        let events = rescale_events_of(map);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].sample_pos, 0);
        assert_eq!(events[1].sample_pos, 192_000);
        assert_eq!(events[1].world_beats, 4.0);
        assert_eq!(events[1].bpm, 120.0);
        // Anchor and both segments map to the same beats at the new rate.
        assert_eq!(hirari_tempo_map_samples_to_beats(map, 192_000, 48_000.0), 4.0);
        assert_eq!(hirari_tempo_map_beats_to_samples(map, 4.0, 48_000.0), 192_000);
        assert_eq!(hirari_tempo_map_beats_to_samples(map, 2.0, 48_000.0), 96_000);
        assert_eq!(hirari_tempo_map_samples_to_beats(map, 96_000, 48_000.0), 2.0);
        assert_eq!(hirari_tempo_map_beats_to_samples(map, 6.0, 48_000.0), 240_000);
        assert_eq!(hirari_tempo_map_samples_to_beats(map, 240_000, 48_000.0), 6.0);
        assert_eq!(hirari_tempo_map_beats_to_samples(map, 8.0, 48_000.0), 288_000);
        let signatures = rescale_signatures_of(map);
        assert_eq!(signatures[1].sample_pos, 192_000);
        assert_eq!(signatures[1].beat, 4.0);
        assert_eq!(signatures[1].numerator, 3);
        hirari_tempo_map_destroy(map);
    }
}

/// 44.1 kHz -> 48 kHz -> 44.1 kHz is the identity on standard positions:
/// every anchor and every beat-quantized conversion returns exactly.
#[test]
fn rescale_round_trip_rate_switch_is_identity_for_standard_positions() {
    let map = hirari_tempo_map_create();
    assert!(!map.is_null());
    unsafe {
        assert!(hirari_tempo_map_clear(map, 44_100.0, 60.0));
        assert!(hirari_tempo_map_add_tempo(
            map, 176_400, 120.0, 44_100.0, false
        ));
        assert!(hirari_tempo_map_rescale_for_sample_rate(map, 48_000.0));
        assert!(hirari_tempo_map_rescale_for_sample_rate(map, 44_100.0));

        let events = rescale_events_of(map);
        assert_eq!(
            events.iter().map(|event| event.sample_pos).collect::<Vec<_>>(),
            vec![0, 176_400]
        );
        assert_eq!(events[1].world_beats, 4.0);
        for (beat, samples) in [(2.0, 88_200), (4.0, 176_400), (6.0, 220_500), (8.0, 264_600)] {
            assert_eq!(hirari_tempo_map_beats_to_samples(map, beat, 44_100.0), samples);
            assert_eq!(hirari_tempo_map_samples_to_beats(map, samples, 44_100.0), beat);
        }
        hirari_tempo_map_destroy(map);
    }
}

/// Downscale collapse: anchors one frame apart at 48 kHz (positions 1 and 2)
/// land on 0 and 1 at 16 kHz, so the first two share position 0. Declared
/// handling: both are retained, in order, never merged — positions stay
/// monotonic non-decreasing, `world_beats`/`bpm` are unchanged, and
/// `beats_to_samples` still separates them by `world_beats`, while
/// `samples_to_beats` at the shared position resolves to the last
/// collapsed anchor (a sub-frame segment has no frame of its own).
#[test]
fn rescale_downscale_collapse_keeps_anchors_monotonic_and_distinct() {
    let map = hirari_tempo_map_create();
    assert!(!map.is_null());
    unsafe {
        assert!(hirari_tempo_map_clear(map, 48_000.0, 120.0));
        assert!(hirari_tempo_map_add_tempo(map, 1, 130.0, 48_000.0, false));
        assert!(hirari_tempo_map_add_tempo(map, 2, 140.0, 48_000.0, false));
        let before = rescale_events_of(map);
        assert_eq!(
            before.iter().map(|event| event.sample_pos).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );

        assert!(hirari_tempo_map_rescale_for_sample_rate(map, 16_000.0));
        let after = rescale_events_of(map);
        assert_eq!(after.len(), before.len(), "collapsed anchors are retained");
        assert_eq!(
            after.iter().map(|event| event.sample_pos).collect::<Vec<_>>(),
            vec![0, 0, 1]
        );
        assert!(after.windows(2).all(|pair| pair[0].sample_pos <= pair[1].sample_pos));
        assert_eq!(
            after.iter().map(|event| event.bpm).collect::<Vec<_>>(),
            vec![120.0, 130.0, 140.0]
        );
        assert_eq!(
            after.iter().map(|event| event.world_beats).collect::<Vec<_>>(),
            before.iter().map(|event| event.world_beats).collect::<Vec<_>>()
        );
        // Shared position 0 resolves to the last collapsed anchor...
        assert_eq!(
            hirari_tempo_map_samples_to_beats(map, 0, 16_000.0),
            before[1].world_beats
        );
        // ...but the third anchor is still reached by its beat.
        assert_eq!(hirari_tempo_map_beats_to_samples(map, before[2].world_beats, 16_000.0), 1);
        hirari_tempo_map_destroy(map);
    }
}

/// Invalid targets and a null map are refused without touching anchors; a
/// rescale to the recorded rate (the project-load case, where the map was
/// authored at the rate `prepare_to_play` is about to publish) is a no-op.
#[test]
fn rescale_rejects_invalid_rates_and_noops_at_the_recorded_rate() {
    assert!(!unsafe {
        hirari_tempo_map_rescale_for_sample_rate(std::ptr::null_mut(), 48_000.0)
    });
    let map = hirari_tempo_map_create();
    assert!(!map.is_null());
    unsafe {
        assert!(hirari_tempo_map_clear(map, 44_100.0, 60.0));
        assert!(hirari_tempo_map_add_tempo(
            map, 176_400, 120.0, 44_100.0, false
        ));
        let before = rescale_events_of(map);
        for invalid in [0.0, -48_000.0, f64::NAN, f64::INFINITY] {
            assert!(!hirari_tempo_map_rescale_for_sample_rate(map, invalid));
            assert_eq!(
                rescale_events_of(map)
                    .iter()
                    .map(|event| event.sample_pos)
                    .collect::<Vec<_>>(),
                before.iter().map(|event| event.sample_pos).collect::<Vec<_>>()
            );
        }
        assert!(hirari_tempo_map_rescale_for_sample_rate(map, 44_100.0));
        assert_eq!(rescale_events_of(map)[1].sample_pos, 176_400);
        hirari_tempo_map_destroy(map);
    }
}

/// Upscaling an anchor near `u64::MAX` saturates instead of wrapping.
#[test]
fn rescale_saturates_instead_of_wrapping() {
    let map = hirari_tempo_map_create();
    assert!(!map.is_null());
    unsafe {
        assert!(hirari_tempo_map_clear(map, 44_100.0, 60.0));
        assert!(hirari_tempo_map_add_tempo(
            map,
            u64::MAX - 5,
            120.0,
            44_100.0,
            false
        ));
        assert!(hirari_tempo_map_rescale_for_sample_rate(map, 88_200.0));
        let events = rescale_events_of(map);
        assert_eq!(events[0].sample_pos, 0);
        assert_eq!(events[1].sample_pos, u64::MAX);
        hirari_tempo_map_destroy(map);
    }
}
