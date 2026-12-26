

// The save snapshot drops memberless VCA groups, so one in a saved
// document would silently vanish on the next save.
#[test]
fn a_vca_group_with_no_members_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vca-empty");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    document.vca_groups = vec![crate::project_contracts::VcaGroupContract {
        id: 9,
        gain: 1.0,
        track_ids: vec![],
    }];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a memberless VCA group must be refused");
    assert!(
        error.to_string().contains("VCA group 9"),
        "the refusal must name the VCA group: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// The layout writer emits sidechain routes grouped by destination track
// in document order and the loader collects them back in that order, so
// an interleaved table would be rewritten by a reload.
#[test]
fn interleaved_sidechain_routes_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("sidechain-order");
    let first = fixture.core.add_audio_track();
    let second = fixture.core.add_audio_track();
    let third = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    assert_ne!(third, 0);
    let mut document = fixture.document();
    let route = |source_id, destination_id, plugin_index| {
        crate::project_contracts::SidechainRouteContract {
            source_id,
            destination_id,
            plugin_index,
            tap_point: 2,
        }
    };
    document.sidechain_routes = vec![
        route(first, second, 0),
        route(first, third, 0),
        route(third, second, 1),
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an interleaved sidechain table must be refused");
    assert!(
        error.to_string().contains("canonical destination-track order"),
        "the refusal must name the sidechain order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Same regrouping for feedback routes, grouped by source track.
#[test]
fn interleaved_feedback_routes_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("feedback-order");
    let first = fixture.core.add_audio_track();
    let second = fixture.core.add_audio_track();
    let third = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    assert_ne!(third, 0);
    let mut document = fixture.document();
    let route = |source_id, destination_id| crate::project_contracts::FeedbackRouteContract {
        source_id,
        destination_id,
        gain: 1.0,
    };
    document.feedback_routes = vec![
        route(second, first),
        route(first, second),
        route(second, third),
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an interleaved feedback table must be refused");
    assert!(
        error.to_string().contains("canonical source-track order"),
        "the refusal must name the feedback order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Freeze artifacts are derived one per frozen track in document order,
// so a table in any other order would be rewritten by the next save.
#[test]
fn freeze_artifacts_out_of_track_order_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("freeze-order");
    let first = fixture.core.add_audio_track();
    let second = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    let mut document = fixture.document();
    let sample_rate = document.sample_rate.round() as u32;
    let artifact = |track_id| crate::project_contracts::FreezeArtifactContract {
        track_id,
        project_generation: 1,
        audio_generation: 1,
        total_samples: 4_800,
        sample_rate,
        path: format!("freeze-{track_id}.wav"),
        content_checksum: 1,
    };
    document.freeze_artifacts = vec![artifact(second), artifact(first)];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an out-of-order freeze table must be refused");
    assert!(
        error.to_string().contains("canonical track order"),
        "the refusal must name the freeze order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// A canonical save writes regions grouped by track in document order,
// each track's regions sorted by start (the region store inserts sorted
// by timeline start). A reversed table would be regrouped and re-sorted
// on load, rewriting the file on the next save.
#[test]
fn regions_out_of_canonical_order_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("region-order");
    let first = fixture.core.add_audio_track();
    let second = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    let wav = fixture.directory.join("region-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    let path = wav.to_string_lossy();
    assert!(fixture.core.add_region(second, path.as_ref(), 0.0));
    assert!(fixture.core.add_region(first, path.as_ref(), 0.0));
    let mut document = fixture.document();
    assert_eq!(document.regions.len(), 2);
    document.regions.reverse();
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a reversed region table must be refused");
    assert!(
        error.to_string().contains("canonical track/start order"),
        "the refusal must name the region order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn regions_out_of_start_order_within_a_track_are_refused() {
    let fixture = CoreProjectLoadFixture::new("region-start-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-start-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    let path = wav.to_string_lossy();
    assert!(fixture.core.add_region(audio, path.as_ref(), 0.0));
    assert!(fixture.core.add_region(audio, path.as_ref(), 1.0));
    let mut document = fixture.document();
    assert_eq!(document.regions.len(), 2);
    document.regions.reverse();
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a start-reversed region table must be refused");
    assert!(
        error.to_string().contains("canonical track/start order"),
        "the refusal must name the region order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Two regions can share a start on one track. The store inserts sorted
// by start, and equal starts must keep insertion order: a binary-search
// insert lands at an arbitrary equal position, so the pair swapped on
// every reload and the region table never reached a fixed point.
#[test]
fn same_start_regions_keep_their_order_across_a_reload() {
    let fixture = CoreProjectLoadFixture::new("region-same-start");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let long_wav = fixture.directory.join("region-same-start-long.wav");
    write_test_tone_wav(&long_wav, 48_000, 4_800);
    let short_wav = fixture.directory.join("region-same-start-short.wav");
    write_test_tone_wav(&short_wav, 48_000, 2_400);
    assert!(fixture
        .core
        .add_region(audio, long_wav.to_string_lossy().as_ref(), 0.0));
    assert!(fixture
        .core
        .add_region(audio, short_wav.to_string_lossy().as_ref(), 0.0));
    let lengths = |document: &crate::project::ProjectDocument| {
        document
            .regions
            .iter()
            .map(|region| region.length)
            .collect::<Vec<_>>()
    };
    let document = fixture.document();
    let before = lengths(&document);
    assert_eq!(before.len(), 2);
    assert!(before[0] > before[1], "long region must come first: {before:?}");
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let reloaded = fixture.document();
    assert_eq!(lengths(&reloaded), before);
}

// Mix snapshot parameter keys are a persisted HashMap-sized table: with
// hash iteration order the saved JSON keys shuffled on every save, so
// the file bytes never stabilized across a reload. The table is a
// BTreeMap now; serialization must come out in ascending key order and
// survive a full save/load/save cycle byte-identically (for this table).
#[test]
fn mix_snapshot_parameter_keys_serialize_in_ascending_order() {
    let fixture = CoreProjectLoadFixture::new("snapshot-key-order");
    let audio = fixture.core.add_audio_track();
    let midi = fixture.core.add_midi_track();
    assert_ne!(audio, 0);
    assert_ne!(midi, 0);
    let mut document = fixture.document();
    document.mix_snapshots = vec![crate::snapshots::MixSnapshot {
        name: "Scene".to_string(),
        parameter_states: [
            (midi * 4 + 1, 0.25),
            (audio * 4 + 3, 1.0),
            (audio * 4, 0.5),
            (midi * 4, 0.75),
        ]
        .into_iter()
        .collect(),
        plugin_states: Vec::new(),
        routing_state: "[]".to_string(),
    }];
    let before = serde_json::to_string(&document.mix_snapshots).unwrap();
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let reloaded = fixture.document();
    let after = serde_json::to_string(&reloaded.mix_snapshots).unwrap();
    assert_eq!(after, before, "snapshot serialization must be stable");
    // Key order in the serialized table must be ascending, not hash order.
    let expected_keys = [audio * 4, audio * 4 + 3, midi * 4, midi * 4 + 1];
    let positions: Vec<usize> = expected_keys
        .iter()
        .filter_map(|key| before.find(&format!("\"{key}\":")))
        .collect();
    assert_eq!(positions.len(), 4, "all snapshot keys present: {before}");
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "snapshot keys must serialize ascending: {before}"
    );
}

// Markers are kept sorted by (beat, id): upserts sort, and restore now
// canonicalizes too, so an out-of-order table would be rewritten.
#[test]
fn out_of_order_markers_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("marker-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let marker = |id, beat| crate::project_contracts::MarkerContract {
        id,
        label: format!("M{id}"),
        beat,
        color: "#646496".to_string(),
        end_beat: None,
    };
    document.markers = vec![marker(2, 8.0), marker(1, 2.0)];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an out-of-order marker table must be refused");
    assert!(
        error.to_string().contains("canonical beat order"),
        "the refusal must name the marker order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn out_of_order_arranger_sections_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("arranger-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let section = |id, start_sample, end_sample| {
        crate::project_contracts::ArrangerSectionContract {
            id,
            name: format!("S{id}"),
            start_sample,
            end_sample,
        }
    };
    document.arranger_sections = vec![section(2, 100, 200), section(1, 0, 100)];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an out-of-order arranger table must be refused");
    assert!(
        error.to_string().contains("canonical timeline order"),
        "the refusal must name the arranger order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// The restore paths canonicalize like the upserts do, which is what
// makes the admission rules above sound: file order cannot smuggle an
// unsorted table into the session store.
#[test]
fn restore_canonicalizes_marker_and_arranger_order() {
    let fixture = CoreProjectLoadFixture::new("restore-order");
    assert!(fixture.core.restore_markers_json(
        "[{\"id\":2,\"label\":\"B\",\"beat\":8.0,\"color\":\"#646496\"},\
         {\"id\":1,\"label\":\"A\",\"beat\":2.0,\"color\":\"#646496\"}]"
    ));
    let markers: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.markers_json()).unwrap();
    let beats: Vec<f64> = markers
        .iter()
        .map(|marker| marker["beat"].as_f64().unwrap())
        .collect();
    assert_eq!(beats, vec![2.0, 8.0]);

    assert!(fixture.core.restore_arranger_sections_json(
        "[{\"id\":2,\"name\":\"B\",\"start_sample\":100,\"end_sample\":200},\
         {\"id\":1,\"name\":\"A\",\"start_sample\":0,\"end_sample\":100}]"
    ));
    let sections: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.arranger_sections_json()).unwrap();
    let ids: Vec<u64> = sections
        .iter()
        .map(|section| section["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids, vec![1, 2]);

    // Ranged markers canonicalize the same way and keep their end; a
    // legacy row without the key restores as a point marker.
    assert!(fixture.core.restore_markers_json(
        "[{\"id\":2,\"label\":\"B\",\"beat\":8.0,\"color\":\"#646496\",\"end_beat\":12.0},\
         {\"id\":1,\"label\":\"A\",\"beat\":2.0,\"color\":\"#646496\"}]"
    ));
    let markers: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.markers_json()).unwrap();
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[0]["id"].as_u64(), Some(1));
    assert!(markers[0].get("end_beat").is_none(), "legacy row must stay a point: {markers:?}");
    assert_eq!(markers[1]["id"].as_u64(), Some(2));
    assert_eq!(markers[1]["end_beat"].as_f64(), Some(12.0));
}

#[test]
fn overlapping_repeat_sections_refused_before_the_write() {
    // Batch 572: overlapping (or out-of-canonical-order) repeat
    // sections are refused at save time, before any file lands.
    let fixture = CoreProjectLoadFixture::new("repeat-overlap");
    let section = |id, start_beat, end_beat| crate::project_contracts::RepeatSectionContract {
        id,
        start_beat,
        end_beat,
    };
    let mut document = fixture.document();
    document.repeat_sections = vec![section(1, 4.0, 16.0), section(2, 12.0, 20.0)];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("overlapping repeat sections must be refused");
    assert!(
        error.to_string().contains("overlap"),
        "the refusal must name the overlap: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());

    let mut document = fixture.document();
    document.repeat_sections = vec![section(2, 16.0, 32.0), section(1, 4.0, 12.0)];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("out-of-order repeat sections must be refused");
    assert!(
        error.to_string().contains("canonical order"),
        "the refusal must name the order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn restore_canonicalizes_repeat_sections_and_rejects_overlap() {
    // Batch 572: restore sorts canonically; overlapping sets and
    // overlapping upserts are refused without touching the store.
    let fixture = CoreProjectLoadFixture::new("repeat-restore");
    assert!(fixture.core.restore_repeat_sections_json(
        "[{\"id\":2,\"start_beat\":16.0,\"end_beat\":32.0},\
         {\"id\":1,\"start_beat\":4.0,\"end_beat\":12.0}]"
    ));
    let sections: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.repeat_sections_json()).unwrap();
    let ids: Vec<u64> = sections
        .iter()
        .map(|section| section["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids, vec![1, 2], "restore canonicalizes to timeline order");

    assert!(!fixture.core.restore_repeat_sections_json(
        "[{\"id\":1,\"start_beat\":4.0,\"end_beat\":16.0},\
         {\"id\":2,\"start_beat\":12.0,\"end_beat\":20.0}]"
    ));
    let sections: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.repeat_sections_json()).unwrap();
    assert_eq!(sections.len(), 2, "refused restore leaves the store intact");

    assert!(!fixture.core.upsert_repeat_section(3, 10.0, 18.0), "overlapping upsert refused");
    assert!(fixture.core.upsert_repeat_section(3, 32.0, 40.0), "touching upsert allowed");
    assert!(fixture.core.delete_repeat_section(3));
    assert!(!fixture.core.delete_repeat_section(3), "second delete is a no-op");
}

#[test]
fn repeat_section_edits_are_undo_recorded() {
    // Batch 573: upsert/delete/clear each record one repeat
    // history entry; undo/redo replay them at native depth 0.
    let fixture = CoreProjectLoadFixture::new("repeat-undo");
    let sections = |core: &crate::HirariCore| -> Vec<crate::project_contracts::RepeatSectionContract> {
        serde_json::from_str(&core.repeat_sections_json()).unwrap()
    };
    assert!(fixture.core.upsert_repeat_section(1, 4.0, 12.0));
    assert!(fixture.core.upsert_repeat_section(2, 16.0, 32.0));
    assert_eq!(sections(&fixture.core).len(), 2);

    fixture.core.undo();
    assert_eq!(sections(&fixture.core).len(), 1, "undo removes the last upsert");
    fixture.core.redo();
    assert_eq!(sections(&fixture.core).len(), 2, "redo restores it");

    assert!(fixture.core.delete_repeat_section(1));
    assert_eq!(sections(&fixture.core).len(), 1);
    fixture.core.undo();
    assert_eq!(sections(&fixture.core).len(), 2, "undo restores the deletion");

    assert!(fixture.core.clear_repeat_sections());
    assert!(sections(&fixture.core).is_empty(), "clear empties the table");
    assert!(!fixture.core.clear_repeat_sections(), "second clear is a no-op");
    fixture.core.undo();
    assert_eq!(sections(&fixture.core).len(), 2, "one undo restores the whole clear");
}

#[test]
fn authored_repeat_jumps_in_engine_chunk_plan() {
    // Batch 574: the published section window drives realtime
    // chunk planning — clamp at the boundary, jump once at the
    // end, fall through when latched, re-arm after a seek back.
    let fixture = CoreProjectLoadFixture::new("repeat-jump");
    let core = &fixture.core;
    assert!(core.upsert_repeat_section(1, 4.0, 12.0));
    let engine = core.engine_opt().expect("engine must exist");
    let state = engine.engine_block_state() as *mut std::ffi::c_void;
    assert!(!state.is_null(), "engine block state must exist");
    let start = core.beats_to_samples(4.0);
    let end = core.beats_to_samples(12.0);
    let restart = 1u64 << 32;
    unsafe {
        crate::engine_block_host::hirari_engine_block_set_playing(state, 1);
        crate::engine_block_host::hirari_engine_block_set_playhead(state, end - 100);
        let plan = crate::engine_block_host::hirari_engine_block_chunk_plan(state, 4096);
        assert_eq!(plan & 0xFFFF_FFFF, 100, "chunk stops at the repeat boundary");
        assert_eq!(plan & restart, 0);

        crate::engine_block_host::hirari_engine_block_set_playhead(state, end);
        let plan = crate::engine_block_host::hirari_engine_block_chunk_plan(state, 4096);
        assert_ne!(plan & restart, 0, "reaching the end requests the jump");
        assert_eq!(
            crate::engine_block_host::hirari_engine_block_playhead(state),
            start,
            "playhead rewound to the section start"
        );

        // Second pass: the latch lets the playhead fall through.
        crate::engine_block_host::hirari_engine_block_set_playhead(state, end);
        let plan = crate::engine_block_host::hirari_engine_block_chunk_plan(state, 4096);
        assert_eq!(plan & restart, 0, "latched section does not jump again");
        assert_eq!(plan & 0xFFFF_FFFF, 4096);

        // Seeking before the start re-arms the section.
        crate::engine_block_host::hirari_engine_block_set_playhead(state, start - 100);
        let _ = crate::engine_block_host::hirari_engine_block_chunk_plan(state, 4096);
        crate::engine_block_host::hirari_engine_block_set_playhead(state, end);
        let plan = crate::engine_block_host::hirari_engine_block_chunk_plan(state, 4096);
        assert_ne!(plan & restart, 0, "re-armed section jumps again");
        assert_eq!(crate::engine_block_host::hirari_engine_block_playhead(state), start);

        crate::engine_block_host::hirari_engine_block_set_playing(state, 0);
    }
}

#[test]
fn repeat_sections_round_trip_through_save_and_load() {
    // Batch 572: authored sections persist in the document and
    // restore on load; an empty table stays out of the file.
    let fixture = CoreProjectLoadFixture::new("repeat-roundtrip");
    assert!(fixture.core.upsert_repeat_section(1, 4.0, 12.0));
    assert!(fixture.core.upsert_repeat_section(2, 16.0, 32.0));
    let mut document = fixture.document();
    assert_eq!(document.repeat_sections.len(), 2, "snapshot carries the sections");
    document
        .save_atomic(&fixture.path)
        .expect("project with repeat sections must save");

    let mut legacy = fixture.document();
    legacy.repeat_sections.clear();
    let legacy_value = serde_json::to_value(&legacy).expect("document serializes");
    assert!(
        legacy_value.get("repeat_sections").is_none(),
        "empty table stays byte-identical for legacy files"
    );

    assert!(fixture.core.restore_repeat_sections_json("[]"));
    assert_eq!(fixture.core.repeat_sections_json(), "[]");
    assert!(
        fixture.core.load_project(&fixture.path),
        "project with repeat sections must load"
    );
    let sections: Vec<crate::project_contracts::RepeatSectionContract> =
        serde_json::from_str(&fixture.core.repeat_sections_json()).unwrap();
    assert_eq!(
        sections,
        vec![
            crate::project_contracts::RepeatSectionContract {
                id: 1,
                start_beat: 4.0,
                end_beat: 12.0,
            },
            crate::project_contracts::RepeatSectionContract {
                id: 2,
                start_beat: 16.0,
                end_beat: 32.0,
            },
        ]
    );
}

#[test]
fn drum_lane_name_overrides_persist_and_label_notes() {
    // Batch 602: custom drum lane names override the GM table
    // in labels + note JSON, persist through save/load, and
    // clear back to the GM entry; invalid sets are refused.
    let fixture = CoreProjectLoadFixture::new("drum-names");
    assert_eq!(fixture.core.drum_lane_label(36), "Bass Drum 1");
    assert!(fixture.core.set_drum_lane_name(36, "Kick"));
    assert_eq!(fixture.core.drum_lane_label(36), "Kick");
    assert!(fixture.core.set_drum_lane_name(36, "My Kick"));
    assert_eq!(fixture.core.drum_lane_label(36), "My Kick");
    assert!(!fixture.core.set_drum_lane_name(37, &"x".repeat(65)), "overlong name refused");
    assert!(!fixture.core.restore_drum_lane_names_json(
        "[{\"pitch\":36,\"name\":\"A\"},{\"pitch\":36,\"name\":\"B\"}]"
    ), "duplicate pitches refused");

    let track = fixture.core.add_midi_track();
    assert_ne!(track, 0);
    fixture.core.set_midi_note(track, 36, 100, 0, 480);
    let json = fixture.core.midi_notes_json();
    assert!(json.contains("\"drum_lane\":\"My Kick\""), "note JSON uses override: {json}");

    let document = fixture.document();
    assert_eq!(document.drum_lane_names.len(), 1);
    document
        .save_atomic(&fixture.path)
        .expect("project with drum lane names must save");
    assert!(fixture.core.restore_drum_lane_names_json("[]"));
    assert_eq!(fixture.core.drum_lane_label(36), "Bass Drum 1");
    assert!(fixture.core.load_project(&fixture.path), "project must load");
    assert_eq!(fixture.core.drum_lane_label(36), "My Kick", "override restored on load");

    assert!(fixture.core.set_drum_lane_name(36, "  "), "whitespace clears the override");
    assert_eq!(fixture.core.drum_lane_label(36), "Bass Drum 1");
    assert!(!fixture.core.set_drum_lane_name(36, ""), "second clear is a no-op");
}

#[test]
fn drum_lane_edits_are_undo_recorded() {
    // Batch 603: set/clear record repeat-style history entries.
    let fixture = CoreProjectLoadFixture::new("drum-undo");
    assert!(fixture.core.set_drum_lane_name(36, "Kick"));
    assert_eq!(fixture.core.drum_lane_label(36), "Kick");
    fixture.core.undo();
    assert_eq!(fixture.core.drum_lane_label(36), "Bass Drum 1", "undo removes the override");
    fixture.core.redo();
    assert_eq!(fixture.core.drum_lane_label(36), "Kick", "redo restores it");

    assert!(fixture.core.set_drum_lane_name(38, "Snarey"));
    assert!(fixture.core.set_drum_lane_name(36, "   "), "clearing records too");
    assert_eq!(fixture.core.drum_lane_label(36), "Bass Drum 1");
    fixture.core.undo();
    assert_eq!(fixture.core.drum_lane_label(36), "Kick", "undo restores the clear");
    assert_eq!(fixture.core.drum_lane_label(38), "Snarey");
}

#[test]
fn marker_range_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("marker-range-refused");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    for end_beat in [4.0, 2.0] {
        let mut document = fixture.document();
        document.markers = vec![crate::project_contracts::MarkerContract {
            id: 1,
            label: "Verse".to_string(),
            beat: 4.0,
            color: "#646496".to_string(),
            end_beat: Some(end_beat),
        }];
        let error = document
            .save_atomic(&fixture.path)
            .expect_err("a marker range with end <= beat must be refused");
        assert!(
            error.to_string().contains("invalid arrangement marker"),
            "the refusal must name the marker range: {error}"
        );
        assert!(!std::path::Path::new(&fixture.path).exists());
    }
}

#[test]
fn marker_range_survives_the_document_round_trip() {
    let fixture = CoreProjectLoadFixture::new("marker-range-roundtrip");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);

    let mut document = fixture.document();
    document.markers = vec![crate::project_contracts::MarkerContract {
        id: 1,
        label: "Verse".to_string(),
        beat: 4.0,
        color: "#646496".to_string(),
        end_beat: Some(12.0),
    }];
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    // The document writer pretty-prints, so the key carries a space.
    assert!(raw.contains("\"end_beat\": 12.0"), "ranged marker must serialize its end: {raw}");

    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.markers.len(), 1);
    assert_eq!(loaded.markers[0].end_beat, Some(12.0));

    // A point marker omits the key entirely (legacy byte-stability), and
    // loading + resaving it reproduces the same bytes.
    let mut document = fixture.document();
    document.markers = vec![crate::project_contracts::MarkerContract {
        id: 1,
        label: "Verse".to_string(),
        beat: 4.0,
        color: "#646496".to_string(),
        end_beat: None,
    }];
    document.save_atomic(&fixture.path).unwrap();
    let first = std::fs::read(&fixture.path).unwrap();
    let first_text = String::from_utf8_lossy(&first);
    assert!(
        !first_text.contains("end_beat"),
        "a point marker must not serialize an end_beat key: {first_text}"
    );
    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.markers[0].end_beat, None);
    let second_path = fixture.directory.join("resaved-legacy.hirari").to_string_lossy().into_owned();
    loaded.save_atomic(&second_path).unwrap();
    let second = std::fs::read(&second_path).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&second),
        String::from_utf8_lossy(&first),
        "a legacy point marker must resave byte-for-byte"
    );
}

#[test]
fn marker_range_upsert_and_set_semantics() {
    let fixture = CoreProjectLoadFixture::new("marker-range-set");
    // The offline core seeds START/DEVELOPMENT markers; address id 7 only.
    let marker_seven = |core: &crate::HirariCore| {
        let markers: Vec<serde_json::Value> =
            serde_json::from_str(&core.markers_json()).unwrap();
        markers
            .into_iter()
            .find(|marker| marker["id"].as_u64() == Some(7))
            .expect("marker 7 must exist")
    };
    assert!(fixture
        .core
        .upsert_marker_with_end_beat(7, "Chorus", 4.0, "#646496", Some(12.0)));
    assert_eq!(marker_seven(&fixture.core)["end_beat"].as_f64(), Some(12.0));

    // An invalid end is refused and leaves the stored marker untouched.
    assert!(!fixture.core.set_marker_range(7, Some(4.0)));
    assert!(!fixture.core.set_marker_range(7, Some(2.0)));
    assert_eq!(marker_seven(&fixture.core)["end_beat"].as_f64(), Some(12.0));

    // Unknown ids are refused.
    assert!(!fixture.core.set_marker_range(999, Some(8.0)));
    assert!(!fixture.core.set_marker_range(999, None));

    // None clears the range back to a point marker.
    assert!(fixture.core.set_marker_range(7, None));
    let cleared = marker_seven(&fixture.core);
    assert!(cleared.get("end_beat").is_none(), "cleared marker must omit end_beat: {cleared:?}");

    // The point upsert is a whole-struct replace: it clears ranges too.
    assert!(fixture.core.set_marker_range(7, Some(12.0)));
    assert!(fixture.core.upsert_marker(7, "Chorus", 4.0, "#646496"));
    let cleared = marker_seven(&fixture.core);
    assert!(cleared.get("end_beat").is_none(), "point upsert must clear the range: {cleared:?}");
}
