#[test]
fn time_warp_moves_a_barline_to_a_sample_and_verifies() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(48_000, 512));
    assert!(core.set_tempo_event(0.0, 120.0, false));
    // At 120 BPM beat 4 lands at 2 s (96,000 samples). Warping it to 3 s
    // needs 80 BPM from the base event.
    let response = core.time_warp_beat_to_sample_json(4.0, 144_000);
    let value: serde_json::Value = serde_json::from_str(&response).expect("time warp JSON");
    assert_eq!(value["ok"], true, "response {response}");
    assert!((value["bpm"].as_f64().unwrap() - 80.0).abs() < 1.0e-3);
    assert_eq!(value["anchor_beat"], 0.0);
    let mapped = core.beats_to_samples(4.0);
    assert!(mapped.abs_diff(144_000) <= 8, "mapped {mapped}");
    let flat = core.get_tempo_events();
    let triples: Vec<(f64, f64, bool)> = flat
        .chunks_exact(3)
        .map(|chunk| (chunk[0], chunk[1], chunk[2] != 0.0))
        .collect();
    assert!(triples
        .iter()
        .any(|(beat, bpm, ramp)| beat.abs() < 1.0e-6
            && (*bpm - 80.0).abs() < 1.0e-3
            && !*ramp));

    // A later anchor (ramp event at beat 4) is selected for beating to 8;
    // the warp rewrites that anchor as a step and lands beat 8 exactly.
    assert!(core.set_tempo_event(4.0, 90.0, true));
    let anchor_sample = core.beats_to_samples(4.0);
    let target = anchor_sample + 96_000;
    let response = core.time_warp_beat_to_sample_json(8.0, target);
    let value: serde_json::Value = serde_json::from_str(&response).expect("second warp JSON");
    assert_eq!(value["ok"], true, "response {response}");
    assert!((value["anchor_beat"].as_f64().unwrap() - 4.0).abs() < 1.0e-3);
    assert!((value["bpm"].as_f64().unwrap() - 120.0).abs() < 1.0e-2);
    assert!(core.beats_to_samples(8.0).abs_diff(target) <= 8);

    // Refusals leave the map alone.
    let before = core.get_tempo_events();
    let invalid: serde_json::Value =
        serde_json::from_str(&core.time_warp_beat_to_sample_json(0.0, 48_000)).unwrap();
    assert_eq!(invalid["code"], "invalid_time_warp_target");
    let before_anchor: serde_json::Value =
        serde_json::from_str(&core.time_warp_beat_to_sample_json(8.0, 1_000)).unwrap();
    assert_eq!(before_anchor["code"], "time_warp_target_before_anchor");
    let too_fast: serde_json::Value =
        serde_json::from_str(&core.time_warp_beat_to_sample_json(8.0, anchor_sample + 100)).unwrap();
    assert_eq!(too_fast["code"], "time_warp_tempo_out_of_range");
    assert_eq!(core.get_tempo_events(), before);
}
