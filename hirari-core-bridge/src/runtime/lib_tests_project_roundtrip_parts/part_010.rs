

#[test]
fn marker_group_undo_with_poisoned_table_restores_group_and_purged_redo() {
    // Round-35 P3: install failure inside the bundled-group undo
    // restores both the popped group (to history) and the
    // same-depth redo entries purged for it (to redo) — nothing is
    // lost, mirroring comping's restore-on-failure.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let _seeded = seed_marker_table_without_history(&core);
    seed_one_native_step(&core);
    assert!(core.move_marker(7, 8.0, None));
    // A branched-future redo entry at the same depth (as if an
    // earlier undo/redo round-trip left one): the group undo would
    // purge it on success — on install failure it must come back.
    let stale = core.marker_history.lock().unwrap().last().unwrap().clone();
    core.marker_redo_history.lock().unwrap().push(stale);
    // `markers` is a RevisionedMutex: poison its inner mutex by
    // panicking while holding a recovering guard.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = core.markers.lock_recover();
        panic!("intentional poison for marker table install failure");
    }));
    core.undo();
    assert_eq!(
        core.marker_history.lock().unwrap().len(),
        1,
        "failed install must restore the group to history"
    );
    assert_eq!(
        core.marker_redo_history.lock().unwrap().len(),
        1,
        "failed install must restore the purged same-depth redo entry"
    );
}

#[test]
#[test]
fn project_rollback_capture_restores_seeded_project() {
    // Round-36 P3: the public capture/restore pair (template starter
    // transaction) snapshots the outgoing project and restores it
    // verbatim after a destructive new_project.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let track = core.add_audio_track();
    assert_ne!(track, 0);
    assert!(core.set_track_name(track, "KeepMe"));
    assert!(core.upsert_marker(7, "Chorus", 4.0, "#646496"));
    let markers_before = core.markers_json();
    let capture = core
        .capture_project_rollback()
        .expect("capture must succeed with an engine attached");
    core.new_project();
    assert_ne!(
        core.markers_json(),
        markers_before,
        "new_project must clear the seeded markers before restore"
    );
    assert!(core.restore_project_rollback(&capture));
    assert_eq!(core.markers_json(), markers_before);
    assert!(
        core.get_project_layout_json().contains("KeepMe"),
        "restored project must carry the seeded track"
    );
}

/// Round-35 P2-1 (integrated trigger): cap 8 with 20 moves at native
/// depth 1 followed by one move at depth 2 keeps 8 entries (7 depth-1
/// survivors + the depth-2 entry) instead of draining all 20 depth-1
/// entries. Undoing the depth-2 step bundles the depth-2 entry;
/// undoing the depth-1 step bundles the surviving depth-1 entries,
/// installing the earliest survivor's `before` — the thirteen
/// trimmed-away earliest moves stay applied, as under any cap trim.
#[test]
fn marker_history_trim_p2_1_trigger_keeps_surviving_depth1_group() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.set_undo_max_depth(8), "live setter must apply");
    let seeded = seed_marker_table_without_history(&core);
    let mut tables = vec![seeded.clone()];

    seed_one_native_step(&core);
    for step in 0..20 {
        assert!(core.move_marker(7, 5.0 + f64::from(step), None));
        tables.push(core.markers_json());
    }

    seed_one_native_step(&core);
    assert!(core.move_marker(7, 25.0, None));
    let after_depth2_move = core.markers_json();

    let history = core.marker_history.lock().unwrap();
    let depths: Vec<u32> = history
        .iter()
        .map(|entry| entry.depth_after)
        .collect();
    assert_eq!(
        depths,
        [1, 1, 1, 1, 1, 1, 1, 2],
        "recording the depth-2 move must drain exactly one oldest entry"
    );
    assert_eq!(
        serde_json::to_string(&history[0].before).unwrap(),
        tables[13],
        "the earliest survivor is the 14th depth-1 move"
    );
    drop(history);

    // Native undo of the depth-2 step bundles the depth-2 entry.
    core.undo();
    assert_eq!(core.markers_json(), tables[20]);

    // Native undo of the depth-1 step bundles the seven survivors,
    // installing the earliest survivor's `before` (tables[13]). The
    // thirteen trimmed-away earliest moves remain applied — declared
    // cap semantics, not a resurrection of the seeded table.
    core.undo();
    assert_eq!(core.markers_json(), tables[13]);
    assert_ne!(core.markers_json(), seeded);
    assert!(core.marker_history.lock().unwrap().is_empty());
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 8);

    core.redo();
    assert_eq!(core.markers_json(), tables[20]);
    core.redo();
    assert_eq!(core.markers_json(), after_depth2_move);
    assert_eq!(core.marker_history.lock().unwrap().len(), 8);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
}

/// Round-34 P3-11: `add_chord_event` (the former inline recorder)
/// trims through the shared recorder at the undo-depth cap; undo
/// walks the surviving entries and redo restores them within cap.
#[test]
fn chord_history_is_trimmed_to_undo_depth_cap() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.set_undo_max_depth(8), "live setter must apply");
    assert_eq!(core.undo_max_depth(), 8);
    assert_eq!(core.undo_depth(), 0, "chord adds must not add native depth");
    let mut tables = vec![core.chord_track_json()];

    for step in 0..12 {
        assert!(core.add_chord_event(
            480 * u64::from(step as u32 + 1),
            60,
            vec![0, 4, 7],
            &format!("C{}", step + 1),
        ));
        tables.push(core.chord_track_json());
    }
    let history = core.chord_history.lock().unwrap();
    assert_eq!(history.len(), 8, "chord history must stop at the cap");
    assert_eq!(
        serde_json::to_string(&history[0].before).unwrap(),
        tables[4],
        "the four oldest entries must be trimmed away"
    );
    drop(history);
    assert!(core.chord_redo_history.lock().unwrap().is_empty());

    for expected in (4..12).rev() {
        core.undo();
        assert_eq!(core.chord_track_json(), tables[expected]);
    }
    core.undo();
    assert_eq!(core.chord_track_json(), tables[4]);
    assert_eq!(
        core.chord_redo_history.lock().unwrap().len(),
        8,
        "redo holds exactly the entries undo moved out of the capped history"
    );

    for expected in 5..=12 {
        core.redo();
        assert_eq!(core.chord_track_json(), tables[expected]);
    }
    assert_eq!(core.chord_history.lock().unwrap().len(), 8);
    assert!(core.chord_redo_history.lock().unwrap().is_empty());
}

fn groove_contract(id: u32) -> crate::project_contracts::GrooveMapContract {
    crate::project_contracts::GrooveMapContract {
        id,
        name: format!("Groove {id}"),
        points: vec![
            crate::project_contracts::GroovePointContract {
                source_tick: 0,
                tick_offset: 10,
                velocity_mult: 1.0,
            },
            crate::project_contracts::GroovePointContract {
                source_tick: 960,
                tick_offset: -20,
                velocity_mult: 1.5,
            },
        ],
        length_ticks: 0,
    }
}

#[test]
fn groove_templates_survive_document_and_core_round_trip() {
    let fixture = CoreProjectLoadFixture::new("groove-roundtrip");
    let mut wrapped = groove_contract(3);
    wrapped.length_ticks = 3_840;
    assert!(fixture.core.upsert_groove(groove_contract(1)));
    assert!(fixture.core.upsert_groove(wrapped.clone()));

    let document = fixture.document();
    assert_eq!(
        document.groove_templates.iter().map(|g| g.id).collect::<Vec<_>>(),
        vec![1, 3],
        "the snapshot must carry templates in canonical id order"
    );
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    assert!(raw.contains("groove_templates"), "templates must serialize: {raw}");

    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.groove_templates, document.groove_templates);
    assert_eq!(loaded.groove_templates[1].length_ticks, 3_840);

    // Hydration through a fresh Core restores the mirror.
    fixture.core.load_project_v2(&fixture.path).unwrap();
    let grooves: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.grooves_json()).unwrap();
    assert_eq!(grooves.len(), 2);
    assert_eq!(grooves[0]["id"].as_u64(), Some(1));
    assert_eq!(grooves[1]["id"].as_u64(), Some(3));
    assert_eq!(grooves[1]["length_ticks"].as_u64(), Some(3_840));
    assert_eq!(grooves[1]["points"][0]["tick_offset"].as_i64(), Some(10));
}

#[test]
fn groove_templates_legacy_document_is_byte_identical_without_key() {
    let fixture = CoreProjectLoadFixture::new("groove-legacy");
    let document = fixture.document();
    assert!(document.groove_templates.is_empty());
    document.save_atomic(&fixture.path).unwrap();
    let first = std::fs::read(&fixture.path).unwrap();
    assert!(
        !String::from_utf8_lossy(&first).contains("groove_templates"),
        "an empty template library must not serialize a key"
    );
    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    let second_path = fixture
        .directory
        .join("resaved-legacy.hirari")
        .to_string_lossy()
        .into_owned();
    loaded.save_atomic(&second_path).unwrap();
    assert_eq!(std::fs::read(&second_path).unwrap(), first);
}

#[test]
fn groove_restore_canonicalizes_id_order() {
    let fixture = CoreProjectLoadFixture::new("groove-restore-order");
    assert!(fixture.core.restore_grooves_json(
        "[{\"id\":3,\"name\":\"C\",\"points\":[{\"source_tick\":0,\"tick_offset\":5,\"velocity_mult\":1.0}]},\
         {\"id\":1,\"name\":\"A\",\"points\":[{\"source_tick\":0,\"tick_offset\":-5}]}]"
    ));
    let grooves: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.grooves_json()).unwrap();
    let ids: Vec<u64> = grooves.iter().map(|g| g["id"].as_u64().unwrap()).collect();
    assert_eq!(ids, vec![1, 3]);
    // Legacy points without velocity_mult restore with the default 1.0.
    assert_eq!(grooves[0]["points"][0]["velocity_mult"].as_f64(), Some(1.0));
    // A duplicate tick inside one template is refused whole.
    assert!(!fixture.core.restore_grooves_json(
        "[{\"id\":9,\"name\":\"bad\",\"points\":[{\"source_tick\":0,\"tick_offset\":0},{\"source_tick\":0,\"tick_offset\":1}]}]"
    ));
    let after: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.grooves_json()).unwrap();
    assert_eq!(after.len(), 2, "a refused restore must leave the store untouched");
}

#[test]
fn groove_upsert_enforces_the_aggregate_point_limit() {
    let fixture = CoreProjectLoadFixture::new("groove-upsert-total");
    let big = |id: u32, count: u64| crate::project_contracts::GrooveMapContract {
        id,
        name: format!("Big {id}"),
        points: (0..count)
            .map(|source_tick| crate::project_contracts::GroovePointContract {
                source_tick,
                tick_offset: 0,
                velocity_mult: 1.0,
            })
            .collect(),
        length_ticks: 0,
    };
    assert!(fixture.core.upsert_groove(big(1, 600_000)));
    assert!(
        !fixture.core.upsert_groove(big(2, 400_001)),
        "a second template pushing the table past 1M points must be refused"
    );
    assert!(
        fixture.core.groove_template(2).is_none(),
        "the refused template must not be stored"
    );
    // Replacing frees the old template's points first.
    assert!(fixture.core.upsert_groove(big(1, 400_000)));
    assert!(
        fixture.core.upsert_groove(big(2, 600_000)),
        "exactly 1M total points is admitted"
    );
    assert!(
        !fixture.core.upsert_groove(big(2, 600_001)),
        "growing a stored template past the aggregate limit must be refused"
    );
    assert_eq!(
        fixture.core.groove_template(2).unwrap().points.len(),
        600_000,
        "a refused replace leaves the stored template untouched"
    );
}

#[test]
fn invalid_groove_templates_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("groove-invalid");
    let mut duplicate_tick = groove_contract(1);
    duplicate_tick.points[1].source_tick = 0;
    let mut offset_too_far = groove_contract(1);
    offset_too_far.points[0].tick_offset = 241;
    let mut nan_velocity = groove_contract(1);
    nan_velocity.points[0].velocity_mult = f32::NAN;
    let cases: Vec<Vec<crate::project_contracts::GrooveMapContract>> = vec![
        vec![groove_contract(1), groove_contract(1)],
        vec![duplicate_tick],
        vec![offset_too_far],
        vec![nan_velocity],
    ];
    for templates in cases {
        let mut document = fixture.document();
        document.groove_templates = templates;
        assert!(
            document.save_atomic(&fixture.path).is_err(),
            "an invalid groove library must be refused"
        );
        assert!(!std::path::Path::new(&fixture.path).exists());
    }
    // The live upsert path refuses the same shapes.
    assert!(!fixture.core.upsert_groove(groove_contract(0)));
    let bad = crate::project_contracts::GrooveMapContract {
        id: 5,
        name: "bad".into(),
        points: vec![crate::project_contracts::GroovePointContract {
            source_tick: 0,
            tick_offset: 241,
            velocity_mult: 1.0,
        }],
        length_ticks: 0,
    };
    assert!(!fixture.core.upsert_groove(bad));
}

fn hitpoint_contract(
    region_id: u32,
    source_sample: u64,
) -> crate::project_contracts::HitpointContract {
    crate::project_contracts::HitpointContract {
        region_id,
        source_sample,
        strength: 2.0,
        manual: true,
    }
}

fn seed_hitpoint_region(fixture: &CoreProjectLoadFixture) -> (u32, u32) {
    let track = fixture.core.add_audio_track();
    assert_ne!(track, 0);
    let wav = fixture.directory.join("hitpoint-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture.core.add_region(
        track,
        wav.to_string_lossy().as_ref(),
        0.0
    ));
    let region = fixture.region_id(track);
    assert_ne!(region, 0);
    (track, region)
}

#[test]
fn hitpoints_survive_document_and_core_round_trip() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-roundtrip");
    let (track, region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_region_hitpoints(
        track,
        region,
        vec![
            hitpoint_contract(region, 1_200),
            hitpoint_contract(region, 2_400),
        ],
    ));

    let document = fixture.document();
    assert_eq!(document.hitpoints.len(), 2);
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    assert!(raw.contains("hitpoints"), "hitpoints must serialize: {raw}");

    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.hitpoints, document.hitpoints);

    // Hydration through the Core restores the mirror (ids re-resolved
    // through the post-load layout, like every other region keyed row).
    fixture.core.load_project_v2(&fixture.path).unwrap();
    let new_track = fixture.layout()[0]["id"].as_u64().unwrap() as u32;
    let new_region = fixture.region_id(new_track);
    let restored: Vec<u64> = fixture
        .core
        .region_hitpoints(new_track, new_region)
        .iter()
        .map(|hitpoint| hitpoint.source_sample)
        .collect();
    assert_eq!(restored, vec![1_200, 2_400]);
}

#[test]
fn hitpoints_legacy_document_is_byte_identical_without_key() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-legacy");
    let document = fixture.document();
    assert!(document.hitpoints.is_empty());
    document.save_atomic(&fixture.path).unwrap();
    let first = std::fs::read(&fixture.path).unwrap();
    assert!(
        !String::from_utf8_lossy(&first).contains("hitpoints"),
        "an empty hitpoint set must not serialize a key"
    );
    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    let second_path = fixture
        .directory
        .join("resaved-legacy.hirari")
        .to_string_lossy()
        .into_owned();
    loaded.save_atomic(&second_path).unwrap();
    assert_eq!(std::fs::read(&second_path).unwrap(), first);
}

#[test]
fn invalid_hitpoints_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-invalid");
    let (_track, region) = seed_hitpoint_region(&fixture);
    let mut nan_strength = hitpoint_contract(region, 1_200);
    nan_strength.strength = f32::NAN;
    let cases: Vec<Vec<crate::project_contracts::HitpointContract>> = vec![
        vec![
            hitpoint_contract(region, 1_200),
            hitpoint_contract(region, 1_200),
        ],
        vec![hitpoint_contract(999_999, 1_200)],
        vec![hitpoint_contract(region, 0)],
        vec![nan_strength],
    ];
    for hitpoints in cases {
        let _ = std::fs::remove_file(&fixture.path);
        let mut document = fixture.document();
        document.hitpoints = hitpoints;
        assert!(
            document.save_atomic(&fixture.path).is_err(),
            "an invalid hitpoint set must be refused"
        );
        assert!(!std::path::Path::new(&fixture.path).exists());
    }
}

#[test]
fn slice_at_hitpoints_splits_in_one_undo_step() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-slice");
    let (track, region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_region_hitpoints(
        track,
        region,
        vec![
            hitpoint_contract(region, 1_200),
            hitpoint_contract(region, 2_400),
        ],
    ));
    let region_count = |fixture: &CoreProjectLoadFixture| {
        let layout = fixture.layout();
        layout
            .as_array()
            .unwrap()
            .iter()
            .find(|track_json| track_json["id"].as_u64() == Some(u64::from(track)))
            .and_then(|track_json| track_json["regions"].as_array())
            .map(|regions| regions.len())
            .unwrap_or(0)
    };
    assert_eq!(region_count(&fixture), 1);
    assert_eq!(
        fixture.core.slice_region_at_hitpoints(track, region, 0.0),
        Some(2),
        "two interior hitpoints must cut twice"
    );
    assert_eq!(region_count(&fixture), 3);
    // The mirror is untouched by slicing (absolute source frames);
    // one undo restores the single region and its hitpoints stay valid.
    fixture.core.undo();
    assert_eq!(region_count(&fixture), 1);
    assert_eq!(
        fixture.core.region_hitpoints(track, region).len(),
        2,
        "undoing the slice must leave the hitpoint mirror valid"
    );
    // Detection on the seeded tone runs to completion (any count,
    // including zero for steady material, is a successful analysis).
    assert!(fixture
        .core
        .detect_region_hitpoints(track, region, 0.5, 0)
        .is_some());
}

fn seed_hitpoint_region_with_hits(fixture: &CoreProjectLoadFixture) -> (u32, u32) {
    let (track, region) = seed_hitpoint_region(fixture);
    assert!(fixture.core.set_region_hitpoints(
        track,
        region,
        vec![
            hitpoint_contract(region, 1_200),
            hitpoint_contract(region, 2_400),
        ],
    ));
    (track, region)
}

#[test]
fn hitpoint_save_filter_trim_strands_then_undo_restores() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-trim-filter");
    let (track, region) = seed_hitpoint_region_with_hits(&fixture);
    // Trim keeping only the last fifth of the source: both seeded
    // points (fractions 0.25/0.5) fall outside the trimmed window.
    // (A 0.2..0.8 trim would keep both interior, stranding nothing.)
    assert!(fixture.core.set_region_trim(track, region, 0.6, 0.8));
    let document = fixture.document();
    assert!(
        document.hitpoints.is_empty(),
        "stranded hitpoints must be filtered out of the saved document: {:?}",
        document.hitpoints
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after trimming hitpoints out of the window");
    assert_eq!(
        fixture.core.region_hitpoints(track, region).len(),
        2,
        "the mirror stays intact so undo can restore validity"
    );
    fixture.core.undo();
    let document = fixture.document();
    assert_eq!(
        document.hitpoints.len(),
        2,
        "undo must make the hitpoints interior again"
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after undoing the trim");
}

#[test]
fn hitpoint_save_filter_slip_past_edge() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-slip-filter");
    // Slip only accepts 1:1 source/timeline rates, so seed the tone at
    // the project rate instead of the shared helper's 48 kHz.
    let track = fixture.core.add_audio_track();
    assert_ne!(track, 0);
    let wav = fixture.directory.join("hitpoint-slip-tone.wav");
    let project_rate = fixture.core.get_sample_rate();
    assert!(project_rate > 0.0);
    write_test_tone_wav(&wav, project_rate as u32, 4_800);
    // Start 48000 timeline samples in (`add_region`'s start is in
    // samples): a slipped source offset must not exceed the region's
    // timeline position in the document builder's trim check.
    assert!(fixture.core.add_region(
        track,
        wav.to_string_lossy().as_ref(),
        48_000.0
    ));
    let region = fixture.region_id(track);
    assert_ne!(region, 0);
    assert!(fixture.core.set_region_hitpoints(
        track,
        region,
        vec![
            hitpoint_contract(region, 1_200),
            hitpoint_contract(region, 2_400),
        ],
    ));
    // Trim to the first half for slip headroom, then slip the source
    // window right past the first hitpoint.
    assert!(fixture.core.set_region_trim(track, region, 0.0, 0.5));
    assert!(fixture.core.slip_region(track, region, 2_000.0));
    let document = fixture.document();
    assert!(
        document.hitpoints.len() < 2,
        "slipped-out hitpoints must be filtered: {:?}",
        document.hitpoints
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after slipping hitpoints out of the window");
    assert_eq!(fixture.core.region_hitpoints(track, region).len(), 2);
}

#[test]
fn hitpoint_save_filter_split_past_hitpoint() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-split-filter");
    let (track, region) = seed_hitpoint_region_with_hits(&fixture);
    let beat = fixture.core.samples_to_beats(1_600);
    assert!(fixture.core.split_region(track, region, beat));
    let document = fixture.document();
    assert!(
        document.hitpoints.len() < 2,
        "hitpoints past the split must be filtered: {:?}",
        document.hitpoints
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after splitting past a hitpoint");
    assert_eq!(fixture.core.region_hitpoints(track, region).len(), 2);
}

#[test]
fn hitpoint_save_after_slice_without_undo() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-slice-filter");
    let (track, region) = seed_hitpoint_region_with_hits(&fixture);
    assert_eq!(fixture.core.slice_region_at_hitpoints(track, region, 0.0), Some(2));
    // No undo: the original region is now only the first slice. Its
    // window still contains the 1200 point; the 2400 point is stranded
    // and must be filtered at save.
    let document = fixture.document();
    assert_eq!(
        document.hitpoints,
        vec![hitpoint_contract(region, 1_200)],
        "hitpoints past the first slice must be filtered: {:?}",
        document.hitpoints
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after slicing at hitpoints without undo");
    assert_eq!(fixture.core.region_hitpoints(track, region).len(), 2);
}

#[test]
fn hitpoint_remove_track_purges_mirror() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-remove-track");
    let (track, region) = seed_hitpoint_region_with_hits(&fixture);
    assert!(fixture.core.remove_track(track));
    assert!(
        fixture.core.region_hitpoints(track, region).is_empty(),
        "remove_track must purge the region's hitpoint mirror rows"
    );
    let document = fixture.document();
    assert!(document.hitpoints.is_empty());
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after remove_track");
}

#[test]
fn hitpoint_duplicate_clones_and_undo_filters() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-duplicate");
    let (track, region) = seed_hitpoint_region_with_hits(&fixture);
    let duplicate_id = fixture.core.duplicate_region(track, region, 4.0);
    assert_ne!(duplicate_id, 0, "duplicate_region must succeed");
    assert_ne!(duplicate_id, region);
    let cloned: Vec<u64> = fixture
        .core
        .region_hitpoints(track, duplicate_id)
        .iter()
        .map(|hitpoint| hitpoint.source_sample)
        .collect();
    assert_eq!(
        cloned,
        vec![1_200, 2_400],
        "the duplicate must carry both hitpoints at the same source samples"
    );
    let document = fixture.document();
    assert_eq!(document.hitpoints.len(), 4);
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed with the duplicated hitpoints");
    fixture.core.undo();
    // The duplicate region is gone; its cloned rows are stranded in the
    // mirror and must be filtered out of the document at save.
    let document = fixture.document();
    assert_eq!(
        document.hitpoints.len(),
        2,
        "only the original region's hitpoints may be saved after undo: {:?}",
        document.hitpoints
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after undoing the duplicate");
}

fn clip_bend_event(
    track_id: u32,
    region_id: u32,
    sample: u64,
    value: i32,
) -> crate::project_contracts::ClipControllerEventContract {
    crate::project_contracts::ClipControllerEventContract {
        track_id,
        region_id,
        kind: crate::project_contracts::ClipControllerKind::PitchBend,
        sample,
        value,
    }
}

fn clip_cc_event(
    track_id: u32,
    region_id: u32,
    number: u8,
    sample: u64,
    value: i32,
) -> crate::project_contracts::ClipControllerEventContract {
    crate::project_contracts::ClipControllerEventContract {
        track_id,
        region_id,
        kind: crate::project_contracts::ClipControllerKind::Cc { number },
        sample,
        value,
    }
}
