use hirari_core_bridge::HirariCore;
use std::time::Instant;

mod support {
    include!("recording_support.rs");
}
use support::native_engine_test_guard;

/// A commercial session is a large one: hundreds of strips, several inserts
/// each, a save/load cycle on demand. This contract builds a 256-track
/// session with three built-in inserts per track, then requires
/// round-tripping without drift, name/effect fidelity, and a deterministic
/// save+load latency budget that stays inside a handful of callback blocks
/// worth of wall-clock on a release build (generous on debug builds where
/// bounds checks and the sanitizer-free extra work dominate).
#[test]
fn two_hundred_fifty_six_tracks_round_trip_inside_budget() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().expect("core must initialize");
    assert!(core.apply_audio_config(48_000, 1024));
    let tracks = 256usize;

    let build_started = Instant::now();
    for track_id in 1..=tracks {
        let tid = u32::try_from(track_id).unwrap();
        let track = core.add_track(0);
        assert_eq!(
            track, tid,
            "track ids must stay dense for the scale contract"
        );
        assert!(core.add_plugin(tid, 0), "compressor on track {tid}");
        assert!(core.add_plugin(tid, 6), "parametric EQ on track {tid}");
        assert!(core.add_plugin(tid, 2), "pro limiter on track {tid}");
        assert!(core.set_volume(
            tid,
            0.25 + f32::from(u16::try_from(track_id).unwrap()) * 0.001
        ));
        assert!(core.set_track_name(tid, &format!("Strip {track_id}")));
    }
    let build_elapsed = build_started.elapsed();
    println!("HIRARI_SCALE_EVIDENCE build 256 tracks x 3 plugins: {build_elapsed:?}");

    let path = std::env::temp_dir().join(format!(
        "hirari-scale-contract-{}.hirari",
        std::process::id()
    ));
    let path_text = path
        .to_str()
        .expect("temporary path must be UTF-8")
        .to_owned();

    let save_started = Instant::now();
    assert!(core.save_project(&path_text), "the scale project must save");
    let save_elapsed = save_started.elapsed();

    // Rebuild from disk through the portable loader and confirm nothing
    // drifted: layout length, the naming pattern and one plugin shape.
    let load_started = Instant::now();
    assert!(core.load_project(&path_text), "the scale project must load");
    let load_elapsed = load_started.elapsed();

    let layout = core.get_project_layout_json();
    let parsed: serde_json::Value =
        serde_json::from_str(&layout).expect("layout must be valid JSON");
    let layout_tracks = parsed
        .as_array()
        .expect("layout must be a track array")
        .len();
    assert_eq!(layout_tracks, tracks, "strip count at load time");
    assert!(
        layout.contains("Strip 256"),
        "naming must survive the round trip"
    );
    for track_id in 1..=tracks {
        let track = parsed
            .as_array()
            .unwrap()
            .iter()
            .find(|track| {
                track.get("id").and_then(serde_json::Value::as_u64) == Some(track_id as u64)
            })
            .unwrap_or_else(|| panic!("track {track_id} missing after load"));
        let plugin_types = track
            .get("plugin_types")
            .and_then(serde_json::Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        assert_eq!(plugin_types, 3, "plugin slots on track {track_id}");
        let volume = track
            .get("volume")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or_default();
        let expected = 0.25 + f64::from(u16::try_from(track_id).unwrap()) * 0.001;
        assert!(
            (volume - expected).abs() < 1e-3,
            "fader on track {track_id}: {volume}"
        );
    }

    println!(
        "HIRARI_SCALE_EVIDENCE save {save_elapsed:?} load {load_elapsed:?} tracks {layout_tracks}"
    );

    // The budget keeps a stale filesystem or a runaway future regression
    // honest: a session of this size must never open on the order of a
    // second in release, and must not explode on a developer machine.
    let (save_budget, load_budget) = if cfg!(debug_assertions) {
        (8_000, 8_000)
    } else {
        (600, 450)
    };
    assert!(
        save_elapsed.as_millis() < save_budget,
        "save took {save_elapsed:?} (budget {save_budget}ms)"
    );
    assert!(
        load_elapsed.as_millis() < load_budget,
        "load took {load_elapsed:?} (budget {load_budget}ms)"
    );

    let _ = std::fs::remove_file(&path);
}
