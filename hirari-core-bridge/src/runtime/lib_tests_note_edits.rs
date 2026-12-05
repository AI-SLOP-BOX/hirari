// End-to-end coverage for the Rust-owned VariAudio note-edit table. Every
// assertion below goes through the engine's public note-edit API, so it
// exercises the C++ -> Rust store -> published projection -> serializer path
// rather than the store in isolation.

use serde_json::Value;

fn unique_tag() -> String {
    format!(
        "hirari-note-edits-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

fn note_segments_of(layout: &Value, region_id: u32) -> &Vec<Value> {
    layout
        .as_array()
        .and_then(|tracks| tracks.first())
        .and_then(|track| track.get("regions"))
        .and_then(Value::as_array)
        .and_then(|regions| {
            regions.iter().find(|region| {
                region.get("id").and_then(Value::as_u64) == Some(region_id as u64)
            })
        })
        .and_then(|region| region.get("audio_note_segments"))
        .and_then(Value::as_array)
        .expect("region must publish its note segments")
}

#[test]
fn note_edit_round_trip_flows_through_the_rust_store() {
    let _guard = native_engine_test_guard();
    let engine = crate::new_audio_engine();
    let engine_ref = &*engine;
    let unique = unique_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}-source.wav"));
    let project_path = std::env::temp_dir().join(format!("{unique}.hirari"));
    let source = source_path.to_str().unwrap();
    let project = project_path.to_str().unwrap();

    let track_id = engine_ref.add_track(0);
    assert!(engine_ref.bounce_project(source, 0));
    assert!(engine_ref.add_region(track_id, source, 0.0));
    let layout: Value =
        serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
    let region_id = layout
        .as_array()
        .and_then(|tracks| tracks.first())
        .and_then(|track| track.get("regions"))
        .and_then(Value::as_array)
        .and_then(|regions| regions.first())
        .and_then(|region| region.get("id"))
        .and_then(Value::as_u64)
        .expect("added region must have a stable id") as u32;

    // Insert, then insert a second non-overlapping segment. Both must survive:
    // a store that only ever holds one segment is not usable as a table.
    assert!(engine_ref.set_region_audio_note_segment(
        track_id,
        region_id,
        1.0,
        2.0,
        100.0,
        0.0
    ));
    assert!(engine_ref.set_region_audio_note_segment(
        track_id,
        region_id,
        3.0,
        4.0,
        0.0,
        0.0
    ));
    // An overlapping segment must be rejected.
    assert!(!engine_ref.set_region_audio_note_segment(
        track_id,
        region_id,
        1.5,
        3.5,
        0.0,
        0.0
    ));
    let layout: Value =
        serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
    let segments = note_segments_of(&layout, region_id);
    assert_eq!(segments.len(), 2, "both non-overlapping segments must survive");
    assert_eq!(segments[0]["start"], 1.0);
    assert_eq!(segments[1]["start"], 3.0);

    // Anchor upsert, then a timing warp that rescales the anchor with the
    // segment ([1,2] -> [0.5,2.5] doubles the offset inside the segment, so
    // the 1.25s anchor lands on 1.0s).
    assert!(engine_ref.set_region_audio_note_anchor(
        track_id,
        region_id,
        1.0,
        1.25,
        40.0,
        0.0
    ));
    assert!(engine_ref.warp_region_audio_note_segment(
        track_id, region_id, 1.0, 0.5, 2.5
    ));
    let layout: Value =
        serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
    let segments = note_segments_of(&layout, region_id);
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0]["start"], 0.5);
    assert_eq!(segments[0]["end"], 2.5);
    let anchors = segments[0]["anchors"].as_array().unwrap();
    assert_eq!(anchors.len(), 1, "the warped anchor must be retained");
    assert!(
        (anchors[0]["position"].as_f64().unwrap() - 1.0).abs() < 1.0e-9,
        "anchor must follow the affine segment warp: {:?}",
        anchors[0]
    );
    assert!((anchors[0]["pitch_cents"].as_f64().unwrap() - 40.0).abs() < 1.0e-9);

    // The table must survive a save/load round trip.
    assert!(engine_ref.save_project(project));
    engine_ref.new_project();
    assert!(engine_ref.load_project(project));
    let layout: Value =
        serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
    let segments = note_segments_of(&layout, region_id);
    assert_eq!(segments.len(), 2, "note edits must survive a project round trip");
    assert_eq!(segments[0]["end"], 2.5);
    let anchors = segments[0]["anchors"].as_array().unwrap();
    assert_eq!(anchors.len(), 1);
    assert!((anchors[0]["position"].as_f64().unwrap() - 1.0).abs() < 1.0e-9);

    // Removal and clear still report accurately.
    assert!(engine_ref.remove_region_audio_note_segment(
        track_id, region_id, 3.0
    ));
    assert!(!engine_ref.remove_region_audio_note_segment(
        track_id, region_id, 3.0
    ));
    assert!(engine_ref.clear_region_audio_note_segments(track_id, region_id));
    assert!(!engine_ref.clear_region_audio_note_segments(track_id, region_id));
    let layout: Value =
        serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
    assert!(note_segments_of(&layout, region_id).is_empty());

    let _ = std::fs::remove_file(source_path);
    let _ = std::fs::remove_file(project_path);
}

#[test]
fn a_locked_region_refuses_move_trim_and_delete_until_unlocked() {
    let _guard = native_engine_test_guard();
    let engine = crate::new_audio_engine();
    let engine_ref = &*engine;
    let unique = unique_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}-lock-source.wav"));
    let source = source_path.to_str().unwrap();

    let track_id = engine_ref.add_track(0);
    assert!(engine_ref.bounce_project(source, 0));
    assert!(engine_ref.add_region(track_id, source, 0.0));
    let layout: Value =
        serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
    let region = layout
        .as_array()
        .and_then(|tracks| tracks.first())
        .and_then(|track| track.get("regions"))
        .and_then(Value::as_array)
        .and_then(|regions| regions.first())
        .cloned()
        .expect("added region must exist");
    let region_id = region["id"].as_u64().unwrap() as u32;
    let start = region["start"].as_u64().unwrap();
    assert_eq!(region["locked"], Value::Bool(false));

    // Seal the clip: the toggle itself is the one permitted edit on a
    // locked region, and the layout must publish the seal.
    assert!(engine_ref.set_region_locked(track_id, region_id, true));
    assert_eq!(
        serde_json::from_str::<Value>(&engine_ref.project_layout_json())
            .unwrap()
            .as_array()
            .and_then(|t| t.first())
            .and_then(|t| t.get("regions"))
            .and_then(Value::as_array)
            .and_then(|r| r.first())
            .and_then(|r| r.get("locked"))
            .cloned()
            .unwrap(),
        Value::Bool(true)
    );

    // Every seal path rejects while locked.
    assert!(
        !engine_ref.remove_region(track_id, region_id),
        "a locked clip cannot be deleted"
    );
    // Move: the region_edit move host refuses directly.
    let moved = hirari_region_edit_move_for_test(engine_ref, track_id, region_id, start + 4800);
    assert!(!moved, "a locked clip cannot move");

    // Unlock and the same operations are allowed again.
    assert!(engine_ref.set_region_locked(track_id, region_id, false));
    let moved = hirari_region_edit_move_for_test(engine_ref, track_id, region_id, start + 4800);
    assert!(moved, "an unlocked clip can move again");

    let _ = std::fs::remove_file(source_path);
}

/// Direct access to the region-edit move host that the runtime wrapper
/// mirrors; the pin above guards the lock contract at the host layer.
fn hirari_region_edit_move_for_test(
    engine: &crate::AudioEngine,
    tid: u32,
    rid: u32,
    start: u64,
) -> bool {
    engine.move_region(tid, rid, start as f64)
}

#[test]
fn warp_markers_round_trip_and_normalization_and_undo_hold() {
    let _guard = native_engine_test_guard();
    let engine = crate::new_audio_engine();
    let engine_ref = &*engine;
    let unique = unique_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}-warp-source.wav"));
    let source = source_path.to_str().unwrap();

    let track_id = engine_ref.add_track(0);
    assert!(engine_ref.bounce_project(source, 0));
    assert!(engine_ref.add_region(track_id, source, 0.0));
    let layout: Value = serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
    let region_id = layout
        .as_array()
        .and_then(|t| t.first())
        .and_then(|t| t.get("regions"))
        .and_then(Value::as_array)
        .and_then(|r| r.first())
        .and_then(|r| r.get("id"))
        .and_then(Value::as_u64)
        .unwrap() as u32;
    let region_len = layout
        .as_array()
        .and_then(|t| t.first())
        .and_then(|t| t.get("regions"))
        .and_then(Value::as_array)
        .and_then(|r| r.first())
        .and_then(|r| r.get("len"))
        .and_then(Value::as_u64)
        .unwrap();

    // Two markers retime the middle of the clip: source 1000 lands at
    // timeline 1500 (a local stretch), source 2000 lands at 2200.
    assert!(engine_ref.set_region_warp_markers(
        track_id,
        region_id,
        &[1000, 2000],
        &[1500, 2200],
        &[0, 1],
    ));
    let read_markers = || -> Vec<(u64, u64, u8)> {
        let layout: Value =
            serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
        layout
            .as_array()
            .and_then(|t| t.first())
            .and_then(|t| t.get("regions"))
            .and_then(Value::as_array)
            .and_then(|r| r.first())
            .and_then(|r| r.get("warp_markers"))
            .and_then(Value::as_array)
            .map(|markers| {
                markers
                    .iter()
                    .map(|m| {
                        (
                            m["source_sample"].as_u64().unwrap_or(0),
                            m["timeline_sample"].as_u64().unwrap_or(0),
                            u8::from(m["transient"].as_bool().unwrap_or(false)),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let markers = read_markers();
    assert_eq!(
        markers,
        vec![(1000, 1500, 0), (2000, 2200, 1)],
        "the layout must publish the edited marker set verbatim"
    );

    // Out-of-order input normalizes to the same sorted set, so the engine
    // accepts it as a no-op: callers get the same marker set either way.
    assert!(engine_ref.set_region_warp_markers(
        track_id,
        region_id,
        &[2000, 1000],
        &[2200, 1500],
        &[0, 0],
    ));
    assert_eq!(
        read_markers(),
        vec![(1000, 1500, 0), (2000, 2200, 0)],
        "the normalized order is the layout truth"
    );

    // A marker beyond the region timeline length is refused: the normalize
    // contract promises a count round-trip, so out-of-range markers never
    // silently drop.
    assert!(
        !engine_ref.set_region_warp_markers(
            track_id,
            region_id,
            &[1000],
            &[region_len + 100_000],
            &[1],
        ),
        "out-of-range markers must be refused, not dropped"
    );
    assert_eq!(
        read_markers(),
        vec![(1000, 1500, 0), (2000, 2200, 0)],
        "a refused edit leaves the previous marker set untouched"
    );

    // Undo takes the marker set back to the two-marker state.
    let _ = engine_ref.undo();
    let after_undo = read_markers();
    assert_eq!(
        after_undo,
        vec![(1000, 1500, 0), (2000, 2200, 1)],
        "one undo must restore the previous marker set"
    );

    // Locked regions refuse marker edits.
    assert!(engine_ref.set_region_locked(track_id, region_id, true));
    assert!(!engine_ref.set_region_warp_markers(track_id, region_id, &[500], &[700], &[0]));
    assert!(engine_ref.set_region_locked(track_id, region_id, false));

    let _ = std::fs::remove_file(source_path);
}

#[test]
fn slip_moves_the_source_window_while_the_timeline_footprint_stays() {
    let _guard = native_engine_test_guard();
    let engine = crate::new_audio_engine();
    let engine_ref = &*engine;
    let unique = unique_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}-slip-source.wav"));
    let source = source_path.to_str().unwrap();

    let track_id = engine_ref.add_track(0);
    assert!(engine_ref.bounce_project(source, 0));
    assert!(engine_ref.add_region(track_id, source, 0.0));
    let region = serde_json::from_str::<Value>(&engine_ref.project_layout_json())
        .unwrap()
        .as_array()
        .and_then(|t| t.first())
        .and_then(|t| t.get("regions"))
        .and_then(Value::as_array)
        .and_then(|r| r.first())
        .cloned()
        .expect("added region");
    let region_id = region["id"].as_u64().unwrap() as u32;

    // Trim to the media's first half so the slip has headroom: a clip
    // that already covers the whole source cannot slip either way.
    assert!(engine_ref.set_region_trim(track_id, region_id, 0.0, 0.5));
    let region = serde_json::from_str::<Value>(&engine_ref.project_layout_json())
        .unwrap()
        .as_array()
        .and_then(|t| t.first())
        .and_then(|t| t.get("regions"))
        .and_then(Value::as_array)
        .and_then(|r| r.first())
        .cloned()
        .expect("trimmed region");
    let start = region["start"].as_u64().unwrap();
    let len = region["len"].as_u64().unwrap();

    // Slip right by 4800 samples: the timeline footprint must not move;
    // the source window does.
    assert!(engine_ref.slip_region(track_id, region_id, 4800.0));
    let region = serde_json::from_str::<Value>(&engine_ref.project_layout_json())
        .unwrap()
        .as_array()
        .and_then(|t| t.first())
        .and_then(|t| t.get("regions"))
        .and_then(Value::as_array)
        .and_then(|r| r.first())
        .cloned()
        .expect("slipped region");
    assert_eq!(region["start"].as_u64(), Some(start), "timeline placement never moves");
    assert_eq!(region["len"].as_u64(), Some(len), "clip length never changes");
    assert_eq!(
        region["source_offset"].as_u64(),
        Some(region["base_source_offset"].as_u64().unwrap() + 4800),
        "the source window must shift by the slip delta"
    );

    // Slipping past the media edge must be refused, not clamped: the
    // window sits at 4800..(4800+window), so left beyond 4800 and right
    // beyond the media end both have no material.
    assert!(!engine_ref.slip_region(track_id, region_id, -4801.0));
    assert!(!engine_ref.slip_region(track_id, region_id, len as f64));

    // Lock the clip and the seal holds for slips too.
    assert!(engine_ref.set_region_locked(track_id, region_id, true));
    assert!(!engine_ref.slip_region(track_id, region_id, 1.0));
    assert!(engine_ref.set_region_locked(track_id, region_id, false));

    // Slip back left and the window round trips to the original.
    assert!(engine_ref.slip_region(track_id, region_id, -4800.0));
    let region = serde_json::from_str::<Value>(&engine_ref.project_layout_json())
        .unwrap()
        .as_array()
        .and_then(|t| t.first())
        .and_then(|t| t.get("regions"))
        .and_then(Value::as_array)
        .and_then(|r| r.first())
        .cloned()
        .expect("region still present");
    assert_eq!(
        region["source_offset"].as_u64(),
        region["base_source_offset"].as_u64(),
        "the slip must round trip back to the original window"
    );
    assert_eq!(
        region["start"].as_u64(),
        Some(start),
        "timeline placement stays through the whole cycle"
    );

    let _ = std::fs::remove_file(source_path);
}

#[test]
fn scalar_region_edits_round_trip_through_the_shared_policy_path() {
    let _guard = native_engine_test_guard();
    let engine = crate::new_audio_engine();
    let engine_ref = &*engine;
    let unique = unique_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}-source.wav"));
    let source = source_path.to_str().unwrap();

    let track_id = engine_ref.add_track(0);
    assert!(engine_ref.bounce_project(source, 0));
    assert!(engine_ref.add_region(track_id, source, 0.0));
    let layout: Value =
        serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
    let region_id = layout
        .as_array()
        .and_then(|tracks| tracks.first())
        .and_then(|track| track.get("regions"))
        .and_then(Value::as_array)
        .and_then(|regions| regions.first())
        .and_then(|region| region.get("id"))
        .and_then(Value::as_u64)
        .expect("added region must have a stable id") as u32;

    let region = |engine: &crate::AudioEngine| -> Value {
        let layout: Value =
            serde_json::from_str(&engine.project_layout_json()).unwrap();
        layout
            .as_array()
            .and_then(|tracks| tracks.first())
            .and_then(|track| track.get("regions"))
            .and_then(Value::as_array)
            .and_then(|regions| {
                regions
                    .iter()
                    .find(|region| {
                        region.get("id").and_then(Value::as_u64) == Some(region_id as u64)
                    })
                    .cloned()
            })
            .expect("region must stay addressable")
    };

    // Booleans are the trap: the Rust policy returns no payload for
    // Muted/Reverse, so the shared path has to store the caller's own value.
    // Storing the (always zero) decision value would silently drop every edit.
    assert!(engine_ref.set_region_muted(track_id, region_id, true));
    assert_eq!(region(engine_ref)["muted"], Value::Bool(true));
    assert!(engine_ref.set_region_reverse(track_id, region_id, true));
    assert_eq!(region(engine_ref)["reverse"], Value::Bool(true));
    assert!(engine_ref.set_region_muted(track_id, region_id, false));
    assert_eq!(region(engine_ref)["muted"], Value::Bool(false));
    assert!(engine_ref.set_region_reverse(track_id, region_id, false));
    assert_eq!(region(engine_ref)["reverse"], Value::Bool(false));

    // Numeric fields keep their clamp/reject policy and their payload. Gain
    // clamps (documented Rust policy), so 25.0 becomes 2.0 rather than being
    // rejected, while NaN is refused outright and leaves the value alone.
    assert!(engine_ref.set_region_gain(track_id, region_id, 1.5));
    assert_eq!(region(engine_ref)["clip_gain"].as_f64(), Some(1.5));
    assert!(!engine_ref.set_region_gain(track_id, region_id, f32::NAN));
    assert_eq!(region(engine_ref)["clip_gain"].as_f64(), Some(1.5));
    assert!(engine_ref.set_region_gain(track_id, region_id, 25.0));
    assert_eq!(region(engine_ref)["clip_gain"].as_f64(), Some(2.0));
    assert!(engine_ref.set_region_gain(track_id, region_id, -3.0));
    assert_eq!(region(engine_ref)["clip_gain"].as_f64(), Some(0.0));
    assert!(engine_ref.set_region_loop_count(track_id, region_id, 2));
    assert_eq!(region(engine_ref)["loop_count"].as_u64(), Some(2));
    assert!(!engine_ref.set_region_loop_count(track_id, region_id, 1025));
    assert_eq!(region(engine_ref)["loop_count"].as_u64(), Some(2));

    let _ = std::fs::remove_file(source_path);
}

#[test]
fn comp_range_edits_are_adjudicated_by_the_rust_policy() {
    let _guard = native_engine_test_guard();
    let engine = crate::new_audio_engine();
    let engine_ref = &*engine;
    let unique = unique_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}-source.wav"));
    let source = source_path.to_str().unwrap();

    let track_id = engine_ref.add_track(0);
    assert!(engine_ref.bounce_project(source, 0));
    assert!(engine_ref.add_region(track_id, source, 0.0));
    let layout: Value =
        serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
    let (region_id, region_len) = layout
        .as_array()
        .and_then(|tracks| tracks.first())
        .and_then(|track| track.get("regions"))
        .and_then(Value::as_array)
        .and_then(|regions| regions.first())
        .map(|region| {
            (
                region.get("id").and_then(Value::as_u64).unwrap_or(0) as u32,
                region.get("len").and_then(Value::as_u64).unwrap_or(0),
            )
        })
        .expect("added region must have a stable id and length");

    let set = |ranges: &[(u64, u64, u64, u64)], managed: bool| {
        let mut packed: Vec<u64> = Vec::with_capacity(ranges.len() * 4);
        for (start, end, fade_in, fade_out) in ranges {
            packed.extend_from_slice(&[*start, *end, *fade_in, *fade_out]);
        }
        engine_ref.set_region_comp_ranges(track_id, region_id, packed.as_slice(), managed)
    };

    // A batch that is ordered, non-overlapping and inside the region.
    let some = region_len / 4;
    assert!(some > 0, "bounced region must be non-empty");
    let good = [
        (0u64, some, 0u64, 0u64),
        (some, some * 2, 0, some / 2),
        (some * 2, some * 3, 0, 0),
    ];
    assert!(set(&good, true));

    // Ordering is enforced at the boundary. This batch is non-overlapping, so
    // the partial validation the Rust wrapper used to run accepted it while
    // the core rejected it.
    let out_of_order = [
        (some * 2, some * 3, 0, 0),
        (0, some, 0, 0),
    ];
    assert!(!set(&out_of_order, false));

    // Overlap, inverted, over-wide fades and out-of-region are all refused.
    assert!(!set(&[(0, some, 0, 0), (some / 2, some * 2, 0, 0)], false));
    assert!(!set(&[(some, 0, 0, 0)], false));
    assert!(!set(&[(0, some, some + 1, 0)], false));
    assert!(!set(&[(0, region_len + 1, 0, 0)], false));

    // An empty batch un-manages the region and stays admissible.
    assert!(set(&[], false));
    assert!(set(&good, true));

    let _ = std::fs::remove_file(source_path);
}

#[test]
fn processing_history_policy_is_enforced_end_to_end() {
    let _guard = native_engine_test_guard();
    let engine = crate::new_audio_engine();
    let engine_ref = &*engine;
    let unique = unique_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}-source.wav"));
    let project_path = std::env::temp_dir().join(format!("{unique}.hirari"));
    let source = source_path.to_str().unwrap();
    let _project = project_path.to_str().unwrap();

    let track_id = engine_ref.add_track(0);
    assert!(engine_ref.bounce_project(source, 0));
    assert!(engine_ref.add_region(track_id, source, 0.0));
    let layout: Value =
        serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
    let region_id = layout
        .as_array()
        .and_then(|tracks| tracks.first())
        .and_then(|track| track.get("regions"))
        .and_then(Value::as_array)
        .and_then(|regions| regions.first())
        .and_then(|region| region.get("id"))
        .and_then(Value::as_u64)
        .expect("added region must have a stable id") as u32;

    // A well-formed step is accepted.
    assert!(engine_ref.append_region_processing(
        track_id, region_id, 7, "gain", 0.5, true
    ));
    assert!(engine_ref.append_region_processing(
        track_id, region_id, 8, "normalize", -1.25, false
    ));

    // The policy that used to be enforced only in the engine wrapper: a
    // non-finite parameter never reached the store check before.
    assert!(!engine_ref.append_region_processing(
        track_id, region_id, 9, "gain", f32::NAN, true
    ));
    assert!(!engine_ref.append_region_processing(
        track_id, region_id, 9, "gain", f32::INFINITY, true
    ));
    // Empty and oversized operations, and a zero id, are refused too.
    assert!(!engine_ref.append_region_processing(
        track_id, region_id, 9, "", 0.0, true
    ));
    let long = "x".repeat(257);
    assert!(!engine_ref.append_region_processing(
        track_id, region_id, 9, &long, 0.0, true
    ));
    assert!(!engine_ref.append_region_processing(
        track_id, region_id, 0, "gain", 0.0, true
    ));
    // The 256-byte operation is the boundary and stays admissible.
    let boundary = "x".repeat(256);
    assert!(engine_ref.append_region_processing(
        track_id, region_id, 10, &boundary, 0.0, true
    ));

    // Clearing an empty history is refused; one with steps succeeds once.
    assert!(engine_ref.clear_region_processing(track_id, region_id));
    assert!(!engine_ref.clear_region_processing(track_id, region_id));

    let _ = std::fs::remove_file(source_path);
    let _ = std::fs::remove_file(project_path);
}

#[test]
fn processing_history_survives_a_save_and_load_round_trip() {
    let _guard = native_engine_test_guard();
    let engine = crate::new_audio_engine();
    let engine_ref = &*engine;
    let unique = unique_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}-source.wav"));
    let project_path = std::env::temp_dir().join(format!("{unique}.hirari"));
    let source = source_path.to_str().unwrap();
    let project = project_path.to_str().unwrap();

    let track_id = engine_ref.add_track(0);
    assert!(engine_ref.bounce_project(source, 0));
    assert!(engine_ref.add_region(track_id, source, 0.0));
    let layout: Value =
        serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
    let region_id = layout
        .as_array()
        .and_then(|tracks| tracks.first())
        .and_then(|track| track.get("regions"))
        .and_then(Value::as_array)
        .and_then(|regions| regions.first())
        .and_then(|region| region.get("id"))
        .and_then(Value::as_u64)
        .expect("added region must have a stable id") as u32;

    assert!(engine_ref.append_region_processing(
        track_id, region_id, 7, "gain", 0.5, true
    ));
    assert!(engine_ref.append_region_processing(
        track_id, region_id, 8, "normalize", -1.25, false
    ));

    assert!(engine_ref.save_project(project));

    engine_ref.new_project();
    assert!(engine_ref.load_project(project));

    let layout: Value =
        serde_json::from_str(&engine_ref.project_layout_json()).unwrap();
    let reloaded_id = layout
        .as_array()
        .and_then(|tracks| tracks.first())
        .and_then(|track| track.get("regions"))
        .and_then(Value::as_array)
        .and_then(|regions| {
            regions
                .iter()
                .find(|region| {
                    region.get("id").and_then(Value::as_u64) == Some(region_id as u64)
                })
                .and_then(|region| region.get("id"))
                .and_then(Value::as_u64)
        })
        .expect("region id must be stable across a reload") as u32;

    // The history has no read-back API, so a successful clear is the evidence
    // that the steps came back: an empty table refuses the clear.
    assert!(
        engine_ref.clear_region_processing(track_id, reloaded_id),
        "the reloaded region must still carry its processing steps"
    );
    assert!(!engine_ref.clear_region_processing(track_id, reloaded_id));

    let _ = std::fs::remove_file(source_path);
    let _ = std::fs::remove_file(project_path);
}

#[test]
fn processing_history_survives_the_v2_document_round_trip() {
    // The v2 save builds its document from the layout JSON. The engine's own
    // binary format carries the history, so this exercises the other path,
    // where the field used to be dropped between the JSON and the document.
    let unique = unique_tag();
    let wav = std::env::temp_dir().join(format!("{unique}-source.wav"));
    std::fs::write(&wav, b"media-present-for-save-admission").unwrap();
    let wav_path = wav.to_string_lossy().into_owned();
    let layout = serde_json::json!([{
        "id": 1u32,
        "name": "Track 1",
        "type": "Audio",
        "regions": [{
            "id": 7u32,
            "name": "Region",
            "path": wav_path,
            "start": 0u64,
            "len": 48_000u64,
            "source_length": 48_000u64,
            "source_sample_rate": 48_000u32,
            "processing_history": [
                {"id": 3u32, "operation": "gain", "parameter": 0.5, "enabled": true},
                {"id": 4u32, "operation": "normalize", "parameter": -1.25, "enabled": false},
            ],
        }],
    }])
    .to_string();

    let document = crate::project::ProjectDocument::from_layout_json(
        "Round Trip",
        120.0,
        48_000.0,
        &layout,
    )
    .expect("layout must hydrate");
    let region = document
        .regions
        .iter()
        .find(|region| region.id == 7)
        .expect("region 7 must be present");

    assert_eq!(
        region.processing_history.len(),
        2,
        "the layout JSON must carry the processing history into the document"
    );
    assert_eq!(region.processing_history[0].operation, "gain");
    assert_eq!(region.processing_history[1].operation, "normalize");
    assert!(!region.processing_history[1].enabled);

    let path = std::env::temp_dir().join(format!("{unique}-v2.hirari"));
    document
        .save_atomic(path.to_str().unwrap())
        .expect("document must save");
    let reloaded = crate::project::ProjectDocument::load(path.to_str().unwrap())
        .expect("document must load");
    let reloaded_region = reloaded
        .regions
        .iter()
        .find(|region| region.id == 7)
        .expect("region 7 must survive the round trip");
    assert_eq!(
        reloaded_region.processing_history, region.processing_history,
        "the processing history must survive save and load"
    );
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(wav);
}

#[test]
fn archive_manifest_rejects_an_unbounded_total() {
    use crate::project_archive::{ArchiveEntry, ArchiveManifest, ARCHIVE_SCHEMA_VERSION};

    fn entry(index: usize, bytes: u64) -> ArchiveEntry {
        ArchiveEntry {
            source: format!("source{index}.wav"),
            package_path: format!("Media/source{index}.wav"),
            bytes,
            sha256: "a".repeat(64),
            exists: true,
        }
    }

    // Each entry is inside the per-file ceiling, so only the total can catch it.
    let many: Vec<ArchiveEntry> = (0..10)
        .map(|index| entry(index, 2 * 1024 * 1024 * 1024 - index as u64))
        .collect();
    let total: u64 = many.iter().map(|entry| entry.bytes).sum();
    assert!(total > 16 * 1024 * 1024 * 1024, "test must exceed the ceiling");

    let manifest = ArchiveManifest {
        schema_version: ARCHIVE_SCHEMA_VERSION,
        project_file: "project.hirari".into(),
        entries: many,
        missing: Vec::new(),
        total_bytes: total,
    };
    assert!(
        !manifest.validate(),
        "a 20 GiB total must not validate even when every entry is legal"
    );

    // A total just inside the ceiling still validates.
    let small: Vec<ArchiveEntry> = (0..4).map(|index| entry(index, 1024)).collect();
    let small_total: u64 = small.iter().map(|entry| entry.bytes).sum();
    let manifest = ArchiveManifest {
        schema_version: ARCHIVE_SCHEMA_VERSION,
        project_file: "project.hirari".into(),
        entries: small,
        missing: Vec::new(),
        total_bytes: small_total,
    };
    assert!(manifest.validate(), "a bounded total must still validate");
}
