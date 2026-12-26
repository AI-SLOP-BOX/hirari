

#[test]
fn plugin_parameters_snapshot_covers_all_tracks_and_live_values() {
    // REQ-669 contract: one graph-locked call publishes every live track's
    // chain, and the parameters must reflect live set_parameter edits —
    // the numbers the EQ thumbnails will draw.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track_a = core.add_audio_track();
    assert_ne!(track_a, 0);
    let track_b = core.add_audio_track();
    assert_ne!(track_b, 0);
    let eq_type = crate::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
    assert!(core.add_plugin(track_a, eq_type), "parametric EQ add");
    assert!(core.add_plugin(track_b, 1), "limiter-family plugin add");
    assert!(core.set_plugin_parameter(track_a, 0, 0, 0.42));
    assert!(core.set_plugin_bypass(track_b, 0, true));
    let snapshot = core.plugin_parameters_snapshot_json();
    eprintln!("[req669] snapshot={snapshot}");
    let value: serde_json::Value = serde_json::from_str(&snapshot).expect("snapshot json");
    let tracks = value.as_array().expect("array");
    let find = |track: u32| -> serde_json::Value {
        tracks
            .iter()
            .find(|entry| entry["track_id"].as_u64() == Some(track as u64))
            .cloned()
            .expect("track entry")
    };
    let entry_a = find(track_a);
    let entry_b = find(track_b);
    let plugins_a = entry_a["plugins"].as_array().expect("plugins a");
    assert!(!plugins_a.is_empty(), "track A must publish its EQ chain");
    assert_eq!(
        plugins_a[0]["bypassed"].as_bool(),
        Some(false),
        "EQ must not be bypassed"
    );
    let parameters_a = plugins_a[0]["parameters"].as_array().expect("parameters");
    assert_eq!(
        parameters_a.len(),
        crate::parametric_eq::PARAM_COUNT,
        "the parametric EQ must publish every parameter"
    );
    assert!(
        (parameters_a[0].as_f64().unwrap_or(f64::NAN) - 0.42).abs() < 0.02,
        "first parameter must reflect the live 0.42 edit, got {}",
        parameters_a[0]
    );
    let plugins_b = entry_b["plugins"].as_array().expect("plugins b");
    assert!(!plugins_b.is_empty());
    assert_eq!(
        plugins_b[0]["bypassed"].as_bool(),
        Some(true),
        "limiter bypass state must be published"
    );
}

#[test]
fn compressor_gr_amplitude_flows_through_the_batch_snapshot() {
    // The GR meter contract: a dynamics processor publishes its smoothed
    // gain reduction in the REQ-669 batch read; unity processors report
    // exactly 1.0 so no phantom reduction is displayed.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_audio_track();
    assert_ne!(track, 0);
    let compressor_type = 1;
    assert!(core.add_plugin(track, compressor_type), "compressor add");
    let snapshot = core.plugin_parameters_snapshot_json();
    let value: serde_json::Value = serde_json::from_str(&snapshot).expect("snapshot");
    let entry = value
        .as_array()
        .and_then(|tracks| {
            tracks
                .iter()
                .find(|entry| entry["track_id"].as_u64() == Some(u64::from(track)))
        })
        .cloned()
        .expect("track entry");
    let gr = entry["plugins"][0]["gr"].as_f64().expect("gr field");
    eprintln!("[gr] idle compressor gr={gr}");
    assert!(
        (gr - 1.0).abs() < 1.0e-3,
        "an idle compressor must read unity, got {gr}"
    );
}

#[test]
fn midi_playback_range_starting_during_a_sustained_note_renders_audio() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("engine");
    let track = core.add_instrument_track();
    assert_ne!(track, 0);
    let note_start = core.beats_to_samples(1.0);
    let note_end = core.beats_to_samples(9.0);
    core.set_midi_note(track, 45, 100, note_start, note_end - note_start);

    let path = std::env::temp_dir().join(format!("hirari-midi-chase-{}.wav", std::process::id()));
    let path_str = path.to_str().unwrap();
    assert!(core.bounce_project_range(
        path_str, 0, core.beats_to_samples(4.0), core.beats_to_samples(5.0),
    ));
    assert!(core.validate_render_output(path_str, true));
    std::fs::remove_file(path).unwrap();
}
